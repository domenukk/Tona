#[cfg(feature = "std")]
mod std_tests {
    use bevy::prelude::*;
    use vut::Interaction;

    use crate::{
        audio::{
            music::Transport,
            persistence::{
                ClearGraphEvent, CollectAndSaveEvent, ExportEvent, LoadGraphEvent, SaveGraphEvent,
            },
        },
        core::{data_model::GlobalSettings, state::TonaRackState},
        ui::{
            sync::sync_global_settings,
            top_panel::{
                BpmDisplay, BpmIncreaseButton, EditMenu, EditMenuButton, FileMenu, FileMenuButton,
                OfflineRenderTask, RenderProgressText, TopPanelPlugin, TransportLoopButton,
                TransportPlayPauseButton,
            },
            undo::{RedoEvent, UndoEvent},
        },
    };

    fn setup_top_panel_test_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AssetPlugin::default())
            .init_asset::<Font>()
            .add_plugins(bevy::input::InputPlugin)
            .add_plugins(bevy::window::WindowPlugin {
                primary_window: None,
                exit_condition: bevy::window::ExitCondition::DontExit,
                close_when_requested: false,
                ..default()
            })
            .add_message::<SaveGraphEvent>()
            .add_message::<CollectAndSaveEvent>()
            .add_message::<LoadGraphEvent>()
            .add_message::<ClearGraphEvent>()
            .add_message::<ExportEvent>()
            .add_message::<UndoEvent>()
            .add_message::<RedoEvent>()
            .init_resource::<Transport>()
            .init_resource::<TonaRackState>()
            .add_plugins(TopPanelPlugin)
            .add_systems(Update, sync_global_settings);
        app
    }

    #[test]
    fn test_bpm_changes_survive_sync_global_settings_and_sync_display() {
        let mut app = setup_top_panel_test_app();
        app.update();

        let inc_btn = app
            .world_mut()
            .query_filtered::<Entity, With<BpmIncreaseButton>>()
            .single(app.world())
            .expect("BpmIncreaseButton spawned");
        *app.world_mut()
            .get_mut::<Interaction>(inc_btn)
            .expect("Interaction") = Interaction::Pressed;
        app.update();

        assert!(
            (app.world().resource::<Transport>().bpm - 121.0).abs() < 1e-4,
            "BPM button increase must raise Transport BPM to 121.0"
        );
        let state_bpm = app
            .world()
            .resource::<TonaRackState>()
            .get_global::<GlobalSettings>()
            .expect("GlobalSettings exists")
            .bpm;
        assert!(
            (state_bpm - 121.0).abs() < 1e-4,
            "BPM button increase must persist 121.0 into GlobalSettings, got {state_bpm}"
        );

        *app.world_mut()
            .get_mut::<Interaction>(inc_btn)
            .expect("Interaction") = Interaction::None;
        app.world_mut()
            .resource_mut::<TonaRackState>()
            .view
            .translation
            .x = 42.0;
        app.update();

        assert!(
            (app.world().resource::<Transport>().bpm - 121.0).abs() < 1e-4,
            "sync_global_settings must NOT revert BPM after unrelated TonaRackState mutation"
        );

        app.world_mut().resource_mut::<Transport>().bpm = 138.5;
        app.update();

        let bpm_text = app
            .world_mut()
            .query_filtered::<&Text, With<BpmDisplay>>()
            .single(app.world())
            .expect("BpmDisplay text");
        assert_eq!(bpm_text.0, "138.5");
    }

    #[test]
    fn test_transport_play_and_loop_buttons_toggle_state() {
        let mut app = setup_top_panel_test_app();
        app.update();

        let play_btn = app
            .world_mut()
            .query_filtered::<Entity, With<TransportPlayPauseButton>>()
            .single(app.world())
            .expect("TransportPlayPauseButton");
        let loop_btn = app
            .world_mut()
            .query_filtered::<Entity, With<TransportLoopButton>>()
            .single(app.world())
            .expect("TransportLoopButton");

        *app.world_mut()
            .get_mut::<Interaction>(play_btn)
            .expect("Interaction") = Interaction::Pressed;
        *app.world_mut()
            .get_mut::<Interaction>(loop_btn)
            .expect("Interaction") = Interaction::Pressed;
        app.update();

        let transport = app.world().resource::<Transport>();
        assert!(transport.is_playing);
        assert!(transport.loop_enabled);
        assert!(transport.loop_end > transport.loop_start);
    }

    #[test]
    fn test_file_and_edit_menus_are_mutually_exclusive() {
        let mut app = setup_top_panel_test_app();
        app.update();

        let file_btn = app
            .world_mut()
            .query_filtered::<Entity, With<FileMenuButton>>()
            .single(app.world())
            .expect("FileMenuButton");
        let edit_btn = app
            .world_mut()
            .query_filtered::<Entity, With<EditMenuButton>>()
            .single(app.world())
            .expect("EditMenuButton");
        let file_menu = app
            .world_mut()
            .query_filtered::<Entity, With<FileMenu>>()
            .single(app.world())
            .expect("FileMenu");
        let edit_menu = app
            .world_mut()
            .query_filtered::<Entity, With<EditMenu>>()
            .single(app.world())
            .expect("EditMenu");

        *app.world_mut()
            .get_mut::<Interaction>(file_btn)
            .expect("Interaction") = Interaction::Pressed;
        app.update();
        assert_eq!(
            app.world()
                .get::<Node>(file_menu)
                .expect("FileMenu")
                .display,
            Display::Flex
        );
        assert_eq!(
            app.world()
                .get::<Node>(edit_menu)
                .expect("EditMenu")
                .display,
            Display::None
        );

        *app.world_mut()
            .get_mut::<Interaction>(file_btn)
            .expect("Interaction") = Interaction::None;
        *app.world_mut()
            .get_mut::<Interaction>(edit_btn)
            .expect("Interaction") = Interaction::Pressed;
        app.update();
        assert_eq!(
            app.world()
                .get::<Node>(edit_menu)
                .expect("EditMenu")
                .display,
            Display::Flex
        );
        assert_eq!(
            app.world()
                .get::<Node>(file_menu)
                .expect("FileMenu")
                .display,
            Display::None
        );
    }

    #[test]
    fn test_update_render_progress_registered_in_plugin_and_updates_text() {
        let pool = bevy::tasks::AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
        let mut app = setup_top_panel_test_app();
        app.update();

        let (tx, rx) = crossbeam_channel::unbounded();
        tx.send(0.42_f32).expect("send progress");
        let pending_task = pool.spawn(std::future::pending::<()>());
        let pending_entity = app
            .world_mut()
            .spawn(OfflineRenderTask {
                receiver: rx,
                task: pending_task,
            })
            .id();

        app.update();

        let progress_text = app
            .world_mut()
            .query_filtered::<&Text, With<RenderProgressText>>()
            .single(app.world())
            .expect("RenderProgressText spawned");
        assert_eq!(
            progress_text.0, "Rendering: 42%",
            "TopPanelPlugin must run update_render_progress and display render percentage"
        );
        assert!(
            app.world_mut().despawn(pending_entity),
            "Pending test render task entity must despawn"
        );

        let (done_tx, done_rx) = crossbeam_channel::unbounded();
        done_tx.send(1.0_f32).expect("send final progress");
        let completed_task = pool.spawn(async {});
        app.world_mut().spawn(OfflineRenderTask {
            receiver: done_rx,
            task: completed_task,
        });

        for _ in 0..1000 {
            app.update();
            let remaining = app
                .world_mut()
                .query::<&OfflineRenderTask>()
                .iter(app.world())
                .count();
            if remaining == 0 {
                break;
            }
            std::thread::yield_now();
        }

        let remaining = app
            .world_mut()
            .query::<&OfflineRenderTask>()
            .iter(app.world())
            .count();
        assert_eq!(remaining, 0, "Completed OfflineRenderTask must despawn");

        let final_text = app
            .world_mut()
            .query_filtered::<&Text, With<RenderProgressText>>()
            .single(app.world())
            .expect("RenderProgressText");
        assert_eq!(final_text.0, "Render Complete");
    }

    #[test]
    fn test_top_panel_keyboard_toggle_button_and_narrow_portrait_centering() {
        let mut app = setup_top_panel_test_app();
        app.world_mut().spawn((
            Window {
                resolution: bevy::window::WindowResolution::new(411, 891),
                ..default()
            },
            bevy::window::PrimaryWindow,
        ));
        let kb_root = app
            .world_mut()
            .spawn((
                crate::ui::widgets::keyboard::VirtualKeyboardRoot,
                Visibility::Hidden,
            ))
            .id();
        app.add_systems(Update, crate::ui::widgets::keyboard::handle_keyboard_toggle);
        app.update();

        let kb_btn = app
            .world_mut()
            .query_filtered::<Entity, (
                With<crate::ui::top_panel::TopPanelHoverButton>,
                With<crate::ui::widgets::keyboard::KeyboardToggleButton>,
            )>()
            .single(app.world())
            .expect("TopPanel KeyboardToggleButton spawned");

        let panel_node = app
            .world_mut()
            .query_filtered::<&Node, With<crate::ui::top_panel::TopPanel>>()
            .single(app.world())
            .expect("TopPanel Node");
        assert!(
            matches!((panel_node.left, panel_node.right), (Val::Px(l), Val::Px(r)) if (l - 4.0).abs() < 0.5 && (r - 4.0).abs() < 0.5),
            "TopPanel must center symmetrically with 4px edge margins on a 411px portrait phone, got left={:?}, right={:?}",
            panel_node.left,
            panel_node.right
        );

        *app.world_mut()
            .get_mut::<Interaction>(kb_btn)
            .expect("Interaction") = Interaction::Pressed;
        app.update();

        assert_eq!(
            *app.world().get::<Visibility>(kb_root).expect("Visibility"),
            Visibility::Visible,
            "Tapping TopPanel KeyboardToggleButton must show VirtualKeyboardRoot"
        );
    }

    #[test]
    fn test_file_menu_escape_closes_and_resets_armed_clear_confirm() {
        let mut app = setup_top_panel_test_app();
        app.init_resource::<crate::ui::keybindings::EscapeKeyLatch>();
        app.update();

        let file_btn = app
            .world_mut()
            .query_filtered::<Entity, With<FileMenuButton>>()
            .single(app.world())
            .expect("FileMenuButton");
        let file_menu = app
            .world_mut()
            .query_filtered::<Entity, With<FileMenu>>()
            .single(app.world())
            .expect("FileMenu");
        let clear_btn = app
            .world_mut()
            .query_filtered::<Entity, With<crate::ui::top_panel::FileMenuItemClear>>()
            .single(app.world())
            .expect("FileMenuItemClear");

        *app.world_mut()
            .get_mut::<Interaction>(file_btn)
            .expect("Interaction") = Interaction::Pressed;
        app.update();
        assert_eq!(
            app.world().get::<Node>(file_menu).expect("Node").display,
            Display::Flex
        );

        *app.world_mut()
            .get_mut::<Interaction>(file_btn)
            .expect("Interaction") = Interaction::None;
        *app.world_mut()
            .get_mut::<Interaction>(clear_btn)
            .expect("Interaction") = Interaction::Pressed;
        app.update();
        let (armed_text, armed_color) = app
            .world_mut()
            .query_filtered::<(&Text, &TextColor), With<crate::ui::top_panel::ClearButtonText>>()
            .single(app.world())
            .expect("ClearButtonText");
        assert_eq!(armed_text.0, "Clear Patch?");
        assert_eq!(armed_color.0, crate::ui::theme::Theme::ACCENT_ERROR);

        *app.world_mut()
            .get_mut::<Interaction>(clear_btn)
            .expect("Interaction") = Interaction::None;
        app.world_mut()
            .write_message(bevy::input::keyboard::KeyboardInput {
                key_code: KeyCode::Escape,
                logical_key: bevy::input::keyboard::Key::Escape,
                state: bevy::input::ButtonState::Pressed,
                text: None,
                repeat: false,
                window: Entity::PLACEHOLDER,
            });
        app.update();

        assert_eq!(
            app.world().get::<Node>(file_menu).expect("Node").display,
            Display::None,
            "Escape must close open FileMenu"
        );
        assert!(
            app.world()
                .resource::<crate::ui::keybindings::EscapeKeyLatch>()
                .is_consumed(),
            "Closing FileMenu via Escape must consume EscapeKeyLatch"
        );
        let (reset_text, _) = app
            .world_mut()
            .query_filtered::<(&Text, &TextColor), With<crate::ui::top_panel::ClearButtonText>>()
            .single(app.world())
            .expect("ClearButtonText");
        assert_eq!(reset_text.0, "New Patch");
    }

    #[test]
    fn test_bpm_display_horizontal_drag_updates_bpm() {
        let mut app = setup_top_panel_test_app();
        let mut win = Window {
            resolution: (1280u32, 720u32).into(),
            ..default()
        };
        win.set_cursor_position(Some(Vec2::new(600.0, 24.0)));
        let win_ent = app
            .world_mut()
            .spawn((win, bevy::window::PrimaryWindow))
            .id();
        app.update();

        let bpm_disp = app
            .world_mut()
            .query_filtered::<Entity, With<BpmDisplay>>()
            .single(app.world())
            .expect("BpmDisplay");
        *app.world_mut()
            .get_mut::<Interaction>(bpm_disp)
            .expect("Interaction") = Interaction::Pressed;
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .press(MouseButton::Left);
        app.update();

        app.world_mut()
            .get_mut::<Window>(win_ent)
            .expect("Window")
            .set_cursor_position(Some(Vec2::new(620.0, 24.0)));
        app.update();

        let bpm = app.world().resource::<Transport>().bpm;
        assert!(
            (bpm - 130.0).abs() < 0.05,
            "Dragging BpmDisplay +20px horizontally must raise BPM from 120 to 130, got {bpm}"
        );
    }

    #[test]
    fn test_quick_guide_markdown_matches_current_menu_labels_and_web_theme_shortcut() {
        use crate::ui::theme::{CableViewMode, WorkspaceThemeMode};

        let desktop_md = super::super::guide::render_quick_guide_markdown(
            super::super::guide::GuideInputProfile::Desktop,
            124.5,
            WorkspaceThemeMode::Light,
            CableViewMode::Minimal,
        );
        assert!(desktop_md.contains("124.5 BPM"));
        assert!(desktop_md.contains("Light Aluminum"));
        assert!(desktop_md.contains("Minimal"));
        assert!(desktop_md.contains("**Desktop**:"));
        assert!(desktop_md.contains("Save Preset"));
        assert!(desktop_md.contains("Presets..."));
        assert!(desktop_md.contains("Import..."));
        assert!(desktop_md.contains("Export Audio..."));
        assert!(desktop_md.contains("New Patch"));
        assert!(desktop_md.contains("Ctrl+T"));
        assert!(desktop_md.contains("Alt+T"));
        assert!(!desktop_md.contains("Save to Presets"));
        assert!(!desktop_md.contains("Saved Presets"));

        let touch_md = super::super::guide::render_quick_guide_markdown(
            super::super::guide::GuideInputProfile::Touch,
            98.0,
            WorkspaceThemeMode::Dark,
            CableViewMode::Smart,
        );
        assert!(touch_md.contains("98.0 BPM"));
        assert!(touch_md.contains("Dark Obsidian"));
        assert!(touch_md.contains("**Touch**:"));
        assert!(touch_md.contains("Alt+T"));
    }
}
