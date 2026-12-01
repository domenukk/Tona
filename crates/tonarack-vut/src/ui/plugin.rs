use bevy::prelude::*;

#[derive(Debug)]
pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            crate::ui::widgets::mixer::MixerPlugin,
            crate::ui::widgets::score_editor::ScoreEditorPlugin,
            crate::ui::widgets::session_launcher::SessionLauncherPlugin,
            crate::ui::widgets::timeline::TimelinePlugin,
            crate::ui::widgets::transport::TransportPlugin,
        ));

        app.init_resource::<crate::ui::handlers::PreviewPlayerState>();
        app.init_resource::<crate::ui::handlers::ClipDragMemory>();
        app.init_resource::<crate::ui::handlers::ActiveAutomationCurves>();

        app.add_observer(crate::ui::handlers::handle_create_automation_binding)
            .add_observer(crate::ui::handlers::handle_update_pitch_automation)
            .add_observer(crate::ui::handlers::handle_separate_stems)
            .add_observer(crate::ui::handlers::handle_file_browser_file_clicked)
            .add_observer(crate::ui::handlers::handle_clip_drag_start)
            .add_observer(crate::ui::handlers::handle_clip_drag_end)
            .add_observer(crate::ui::handlers::handle_export_request);

        app.add_systems(Update, crate::ui::sync::sync_session_launcher_from_state);
        app.add_systems(Update, crate::ui::handlers::ensure_preview_node_ready);
    }
}
