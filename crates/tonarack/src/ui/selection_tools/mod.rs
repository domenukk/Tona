//! Multi-node selection tool: marquee box-select, rigid move, batch remove, replace, and grouping.

pub mod commands;
pub mod groups;
pub mod toolbar;

use bevy::prelude::*;
pub use commands::{
    BatchMoveNodesCommand, BatchRemoveConnectionsCommand, BatchRemoveNodesCommand,
    BatchReplaceNodesCommand, BatchUpdateParamsCommand, GroupNodesCommand, ParamDeltaEntry,
    ToggleNodeBypassCommand, UngroupNodesCommand, collect_selected_node_ids,
    execute_group_selected_nodes, execute_remove_selected_nodes, execute_replace_selected_nodes,
    execute_ungroup_selected_nodes, match_replacement_port, open_replace_selected_modal,
};
pub use groups::{
    GroupHeaderDragState, NodeGroupFrame, NodeGroupHeader, NodeGroupUngroupBtn,
    handle_node_group_interactions, reconcile_and_layout_node_groups,
};
pub use toolbar::{
    SelectionActionBar, SelectionBarAction, SelectionCountText, SelectionMarqueeOverlay,
    handle_selection_action_bar_clicks, setup_selection_overlays, sync_marquee_overlay,
    sync_selection_action_bar,
};

use crate::ui::{
    interaction::{InteractionMode, InteractionState},
    keybindings::TextInputOrModalGuard,
    theme::{CableViewMode, CanvasToolMode},
    widgets::{Selected, node::NodeViewport},
};

type ShortcutModeResources<'w> = (
    Option<ResMut<'w, CanvasToolMode>>,
    Option<ResMut<'w, CableViewMode>>,
    Option<Res<'w, InteractionState>>,
);

/// Handles conflict-free multi-selection, grouping, replace, and cable-view keyboard shortcuts.
///
/// - `Ctrl/Cmd + A`: select all module cards
/// - `Ctrl/Cmd + G`: group selected modules (`>= 2`)
/// - `Ctrl/Cmd + Shift + G`: ungroup selected module group(s)
/// - `Shift + B`: toggle marquee `BoxSelect` tool (`Shift + Drag` also works anytime)
/// - `Shift + C`: cycle `CableViewMode` (`Smart -> Front -> Minimal`)
/// - `Shift + R`: replace selected module(s) while preserving compatible cables
/// - `Escape`: clear node selection and return to `CanvasToolMode::Navigate`
pub fn handle_selection_shortcuts(
    mut commands: Commands,
    keyboard: Res<ButtonInput<KeyCode>>,
    guard: TextInputOrModalGuard,
    mut escape_latch: Option<ResMut<crate::ui::keybindings::EscapeKeyLatch>>,
    (mut tool_mode, mut cable_mode, interaction_state): ShortcutModeResources,
    all_nodes_q: Query<Entity, With<NodeViewport>>,
    selected_q: Query<Entity, With<Selected>>,
) {
    if guard.is_blocking_shortcuts() {
        return;
    }
    let ctrl = keyboard.any_pressed([
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
    ]);
    let shift = keyboard.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let alt = keyboard.any_pressed([KeyCode::AltLeft, KeyCode::AltRight]);

    if ctrl && !shift && !alt && keyboard.just_pressed(KeyCode::KeyA) {
        for ent in &all_nodes_q {
            commands.entity(ent).insert(Selected);
        }
        return;
    }

    if ctrl && !alt && keyboard.just_pressed(KeyCode::KeyG) {
        if shift {
            commands.queue(execute_ungroup_selected_nodes);
        } else {
            commands.queue(execute_group_selected_nodes);
        }
        return;
    }

    if shift && !ctrl && !alt {
        if keyboard.just_pressed(KeyCode::KeyB)
            && let Some(ref mut tm) = tool_mode
        {
            **tm = tm.toggled();
            return;
        }
        if keyboard.just_pressed(KeyCode::KeyC)
            && let Some(ref mut cm) = cable_mode
        {
            **cm = cm.cycled();
            return;
        }
        if keyboard.just_pressed(KeyCode::KeyR) && !selected_q.is_empty() {
            commands.queue(open_replace_selected_modal);
            return;
        }
    }

    if !ctrl
        && !shift
        && !alt
        && keyboard.just_pressed(KeyCode::Escape)
        && !escape_latch
            .as_deref()
            .is_some_and(crate::ui::keybindings::EscapeKeyLatch::is_consumed)
    {
        let idle = interaction_state
            .as_deref()
            .is_none_or(|is| matches!(is.mode, InteractionMode::Idle));
        if idle {
            let mut cleared_any = false;
            for ent in &selected_q {
                commands.entity(ent).remove::<Selected>();
                cleared_any = true;
            }
            if let Some(ref mut tm) = tool_mode
                && tm.is_box_select()
            {
                **tm = CanvasToolMode::Navigate;
                cleared_any = true;
            }
            if cleared_any && let Some(ref mut latch) = escape_latch {
                latch.consume();
            }
        }
    }
}

/// Plugin registering marquee box selection, floating action bar, node grouping, and batch edits.
#[derive(Debug)]
pub struct SelectionToolsPlugin;

impl Plugin for SelectionToolsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GroupHeaderDragState>()
            .add_systems(Startup, setup_selection_overlays)
            .add_systems(
                Update,
                (
                    handle_selection_shortcuts
                        .after(crate::ui::context_menu::handle_context_menu_input)
                        .after(
                            crate::ui::widgets::documentation_modal::handle_doc_modal_interactions,
                        )
                        .after(crate::ui::library_browser::handle_library_browser_interactions),
                    handle_node_group_interactions
                        .before(crate::ui::interaction::handle_interactions),
                    handle_selection_action_bar_clicks,
                    reconcile_and_layout_node_groups
                        .after(crate::ui::interaction::handle_interactions),
                ),
            )
            .add_systems(
                PostUpdate,
                (sync_marquee_overlay, sync_selection_action_bar)
                    .before(bevy::ui::UiSystems::Layout),
            );
    }
}
