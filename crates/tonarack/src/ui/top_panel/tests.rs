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
            matches!(panel_node.right, Val::Px(r) if (r - 8.0).abs() < 0.5),
            "TopPanel must center horizontally on a 411px portrait phone, got {:?}",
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
}
