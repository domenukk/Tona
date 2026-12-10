use bevy::prelude::*;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
use rfd::FileDialog;
use vut::{Button, Interaction};

use super::{
    AddModuleMenuButton, BpmDecreaseButton, BpmDisplay, BpmIncreaseButton,
    CLEAR_CONFIRM_TIMEOUT_SECS, CableModeButton, ClearButtonText, ClearConfirmState, EditMenu,
    EditMenuButton, EditMenuItemRedo, EditMenuItemUndo, EditMenuSelectionAction, FileMenu,
    FileMenuButton, FileMenuItemClear, FileMenuItemCollectAndSave, FileMenuItemExport,
    FileMenuItemLoad, FileMenuItemSave, PresetsMenuButton, SelectToolButton, ThemeToggleButton,
    TopPanelMenuEntry, TransportLoopButton, TransportPlayPauseButton,
};
#[cfg(feature = "std")]
use crate::audio::persistence::{
    ClearGraphEvent, CollectAndSaveEvent, ExportEvent, SaveGraphEvent,
};
use crate::{
    audio::music::Transport,
    core::{data_model::GlobalSettings, state::TonaRackState},
    ui::theme::{CableViewMode, CanvasToolMode, Theme, WorkspaceThemeMode},
};

/// Default 4-bar loop end in beats (`4 bars × 4 beats`) applied when enabling loop from an invalid range.
const DEFAULT_FOUR_BAR_LOOP_BEATS: f64 = 16.0;
/// Fallback viewport center when no primary window is available.
const FALLBACK_SCREEN_CENTER: Vec2 = Vec2::new(500.0, 320.0);
/// Minimum zoom denominator when mapping screen center to world space.
const MIN_SPAWN_ZOOM: f32 = 0.1;

type FileMenuData = (&'static mut Node, &'static Interaction);
type FileMenuFilter = (With<FileMenu>, Without<Button>, Without<EditMenu>);
type FileMenuQuery<'w, 's> = Query<'w, 's, FileMenuData, FileMenuFilter>;

type EditMenuData = (&'static mut Node, &'static Interaction);
type EditMenuFilter = (With<EditMenu>, Without<Button>, Without<FileMenu>);
type EditMenuQuery<'w, 's> = Query<'w, 's, EditMenuData, EditMenuFilter>;

type BpmDisplayData = (Entity, &'static Interaction, &'static mut Text);
type BpmDisplayFilter = (With<BpmDisplay>, Without<ClearButtonText>);
type BpmDisplayQuery<'w, 's> = Query<'w, 's, BpmDisplayData, BpmDisplayFilter>;

/// Closes open `FileMenu` / `EditMenu` dropdowns and resets any armed `Clear / New` confirmation.
pub fn close_top_panel_dropdowns(world: &mut World) {
    let mut q = world.query_filtered::<&mut Node, Or<(With<FileMenu>, With<EditMenu>)>>();
    for mut node in q.iter_mut(world) {
        if node.display != Display::None {
            node.display = Display::None;
        }
    }
    if let Some(mut confirm) = world.get_resource_mut::<ClearConfirmState>() {
        confirm.pending_since = None;
    }
    let ink = WorkspaceThemeMode::resolve(world.get_resource::<WorkspaceThemeMode>())
        .palette()
        .ink_primary;
    let mut txt_q = world.query_filtered::<(&mut Text, &mut TextColor), With<ClearButtonText>>();
    for (mut txt, mut col) in txt_q.iter_mut(world) {
        if txt.0 != "New Patch" {
            txt.0 = "New Patch".to_string();
        }
        if col.0 != ink {
            col.0 = ink;
        }
    }
}

/// Closes open dropdowns and stacked modals before opening a fresh top-level modal overlay.
pub fn close_other_modals_world(world: &mut World) {
    close_top_panel_dropdowns(world);
    if let Some(mut cm) = world.get_resource_mut::<crate::ui::context_menu::ContextMenuState>()
        && cm.is_open
    {
        cm.is_open = false;
        cm.submit_first_match = false;
    }
    let modals: Vec<Entity> = world
        .query_filtered::<Entity, crate::ui::interaction::params::ModalOverlayFilter>()
        .iter(world)
        .collect();
    for ent in modals {
        if world.entities().contains(ent) {
            world.entity_mut(ent).despawn();
        }
    }
}

type ClearTextQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Text, &'static mut TextColor),
    (With<ClearButtonText>, Without<BpmDisplay>),
>;

/// Button that opens the add-module menu.
type AddModuleButtonFilter = With<AddModuleMenuButton>;

/// System param grouping queries to stay cleanly below Bevy's parameter limit.
#[derive(bevy::ecs::system::SystemParam, Debug)]
pub struct TopPanelQueries<'w, 's> {
    pub file_menu_btn: Query<'w, 's, Ref<'static, Interaction>, With<FileMenuButton>>,
    pub file_menu: FileMenuQuery<'w, 's>,

    pub edit_menu_btn: Query<'w, 's, Ref<'static, Interaction>, With<EditMenuButton>>,
    pub edit_menu: EditMenuQuery<'w, 's>,

    pub presets_menu_btn: Query<'w, 's, Ref<'static, Interaction>, With<PresetsMenuButton>>,
    pub add_module_btn: Query<'w, 's, Ref<'static, Interaction>, AddModuleButtonFilter>,
    pub select_tool_btn:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<SelectToolButton>)>,
    pub cable_mode_btn:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<CableModeButton>)>,
    pub theme_toggle_btn:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<ThemeToggleButton>)>,
    pub play_pause_btn:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<TransportPlayPauseButton>)>,
    pub loop_btn:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<TransportLoopButton>)>,

    pub save_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<FileMenuItemSave>)>,
    pub collect_query: Query<
        'w,
        's,
        &'static Interaction,
        (Changed<Interaction>, With<FileMenuItemCollectAndSave>),
    >,
    pub load_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<FileMenuItemLoad>)>,
    pub export_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<FileMenuItemExport>)>,
    pub clear_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<FileMenuItemClear>)>,

    pub undo_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<EditMenuItemUndo>)>,
    pub redo_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<EditMenuItemRedo>)>,
    pub edit_selection_query: Query<
        'w,
        's,
        (&'static Interaction, &'static EditMenuSelectionAction),
        Changed<Interaction>,
    >,

    pub bpm_dec_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<BpmDecreaseButton>)>,
    pub bpm_inc_query:
        Query<'w, 's, &'static Interaction, (Changed<Interaction>, With<BpmIncreaseButton>)>,
    pub bpm_display_query: BpmDisplayQuery<'w, 's>,
    pub clear_text_query: ClearTextQuery<'w, 's>,
    pub menu_entry_interactions: Query<'w, 's, &'static Interaction, With<TopPanelMenuEntry>>,
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct TopPanelParams<'w, 's> {
    pub commands: Commands<'w, 's>,
    pub queries: TopPanelQueries<'w, 's>,
    pub active_drag: Local<'s, Option<Entity>>,
    pub last_cursor_x: Local<'s, f32>,
    pub window_query: Query<'w, 's, &'static Window, With<bevy::window::PrimaryWindow>>,
    pub overlay_cam_query: Query<'w, 's, Entity, With<crate::ui::editor::OverlayCamera>>,
    pub existing_library_modal:
        Query<'w, 's, Entity, With<crate::ui::library_browser::LibraryBrowserModal>>,
    pub children_query: Query<'w, 's, &'static Children>,
    pub asset_server: Option<Res<'w, AssetServer>>,
    pub tonarack_state: Option<ResMut<'w, TonaRackState>>,
    pub undo_stack: Option<Res<'w, crate::ui::undo::UndoStack>>,
    pub theme_mode: Option<Res<'w, WorkspaceThemeMode>>,
    pub save_events: MessageWriter<'w, SaveGraphEvent>,
    pub collect_events: MessageWriter<'w, CollectAndSaveEvent>,
    pub clear_events: MessageWriter<'w, ClearGraphEvent>,
    pub export_events: MessageWriter<'w, ExportEvent>,
    pub undo_events: MessageWriter<'w, crate::ui::undo::UndoEvent>,
    pub redo_events: MessageWriter<'w, crate::ui::undo::RedoEvent>,
    pub transport: ResMut<'w, Transport>,
    pub mouse_input: Res<'w, ButtonInput<MouseButton>>,
    pub touches: Option<Res<'w, Touches>>,
    pub keyboard: Option<Res<'w, ButtonInput<KeyCode>>>,
    pub escape_latch: Option<ResMut<'w, crate::ui::keybindings::EscapeKeyLatch>>,
    pub clear_confirm: ResMut<'w, ClearConfirmState>,
    pub time: Res<'w, Time>,
}

impl std::fmt::Debug for TopPanelParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TopPanelParams")
            .field("active_drag", &self.active_drag)
            .field("last_cursor_x", &self.last_cursor_x)
            .finish_non_exhaustive()
    }
}

/// Closes both File and Edit dropdown menus.
fn close_file_menu(queries: &mut TopPanelQueries) {
    if let Some((mut style, _)) = queries.file_menu.iter_mut().next()
        && style.display != Display::None
    {
        style.display = Display::None;
    }
    if let Some((mut style, _)) = queries.edit_menu.iter_mut().next()
        && style.display != Display::None
    {
        style.display = Display::None;
    }
}

/// Bundles event writers and state for the file menu handler.
struct FileMenuContext<'a, 'w, 's> {
    commands: &'a mut Commands<'w, 's>,
    overlay_cam: Option<Entity>,
    asset_server: Option<&'a AssetServer>,
    save_events: &'a mut MessageWriter<'w, SaveGraphEvent>,
    collect_events: &'a mut MessageWriter<'w, CollectAndSaveEvent>,
    clear_events: &'a mut MessageWriter<'w, ClearGraphEvent>,
    export_events: &'a mut MessageWriter<'w, ExportEvent>,
    clear_confirm: &'a mut ClearConfirmState,
    ink_primary: Color,
    time: &'a Time,
}

fn handle_file_menu_items(queries: &mut TopPanelQueries, ctx: &mut FileMenuContext<'_, '_, '_>) {
    let save_pressed = queries
        .save_query
        .iter()
        .any(|i| *i == Interaction::Pressed);
    let collect_pressed = queries
        .collect_query
        .iter()
        .any(|i| *i == Interaction::Pressed);
    let load_pressed = queries
        .load_query
        .iter()
        .any(|i| *i == Interaction::Pressed);
    let clear_pressed = queries
        .clear_query
        .iter()
        .any(|i| *i == Interaction::Pressed);
    let export_pressed = queries
        .export_query
        .iter()
        .any(|i| *i == Interaction::Pressed);

    if save_pressed {
        info!("Save Preset Pressed");
        ctx.save_events.write(SaveGraphEvent(None));
        close_file_menu(queries);
    }

    if collect_pressed {
        info!("Collect & Save Pressed");
        #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
        handle_collect_dialog(ctx.collect_events);
        #[cfg(target_os = "android")]
        handle_android_collect(ctx.collect_events);
        #[cfg(target_arch = "wasm32")]
        ctx.collect_events.write(CollectAndSaveEvent(None));
        close_file_menu(queries);
    }

    if load_pressed {
        info!("Presets Pressed");
        if let (Some(overlay_cam), Some(asset_server)) = (ctx.overlay_cam, ctx.asset_server) {
            ctx.commands.queue(close_other_modals_world);
            crate::ui::library_browser::spawn_library_browser_modal_with_filter(
                ctx.commands,
                asset_server,
                overlay_cam,
                crate::ui::library_browser::PresetCategoryFilter::Saved,
            );
        }
        close_file_menu(queries);
    }

    handle_clear_confirm(queries, ctx, clear_pressed);

    if export_pressed {
        info!("Export Pressed");
        if let (Some(overlay_cam), Some(asset_server)) = (ctx.overlay_cam, ctx.asset_server) {
            ctx.commands.queue(close_other_modals_world);
            super::export_modal::spawn_export_settings_modal(
                ctx.commands,
                asset_server,
                overlay_cam,
            );
        } else {
            super::export_modal::trigger_fallback_wav_export(ctx.export_events);
        }
        close_file_menu(queries);
    }
}

fn handle_clear_confirm(
    queries: &mut TopPanelQueries,
    ctx: &mut FileMenuContext<'_, '_, '_>,
    clear_pressed: bool,
) {
    if clear_pressed {
        let elapsed = ctx.time.elapsed_secs_f64();
        if ctx
            .clear_confirm
            .pending_since
            .is_some_and(|t| elapsed - t < CLEAR_CONFIRM_TIMEOUT_SECS)
        {
            info!("Clear Confirmed");
            ctx.clear_events.write(ClearGraphEvent);
            ctx.clear_confirm.pending_since = None;
            for (mut text, mut color) in &mut queries.clear_text_query {
                **text = "New Patch".to_string();
                color.0 = ctx.ink_primary;
            }
            close_file_menu(queries);
        } else {
            ctx.clear_confirm.pending_since = Some(elapsed);
            for (mut text, mut color) in &mut queries.clear_text_query {
                **text = "Clear Patch?".to_string();
                color.0 = Theme::ACCENT_ERROR;
            }
        }
    } else if let Some(pending_since) = ctx.clear_confirm.pending_since
        && ctx.time.elapsed_secs_f64() - pending_since >= CLEAR_CONFIRM_TIMEOUT_SECS
    {
        ctx.clear_confirm.pending_since = None;
        for (mut text, mut color) in &mut queries.clear_text_query {
            **text = "New Patch".to_string();
            color.0 = ctx.ink_primary;
        }
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn handle_collect_dialog(collect_events: &mut MessageWriter<CollectAndSaveEvent>) {
    if let Some(p) = FileDialog::new()
        .set_title("Collect Project Assets")
        .set_file_name("CollectedProject")
        .pick_folder()
    {
        collect_events.write(CollectAndSaveEvent(Some(p.to_string_lossy().into_owned())));
    }
}

#[cfg(target_os = "android")]
fn handle_android_collect(collect_events: &mut MessageWriter<CollectAndSaveEvent>) {
    if let Some(parent) = crate::audio::persistence::resolve_native_user_presets_dir()
        .and_then(|b| b.parent().map(std::path::Path::to_path_buf))
    {
        let out = parent.join("exports").join("CollectedProject");
        collect_events.write(CollectAndSaveEvent(Some(
            out.to_string_lossy().into_owned(),
        )));
    }
}

/// Minimum allowed transport tempo in BPM.
const MIN_TRANSPORT_BPM: f32 = 20.0;
/// Maximum allowed transport tempo in BPM.
const MAX_TRANSPORT_BPM: f32 = 300.0;
/// Step increment/decrement applied by the top-bar BPM arrow buttons.
const BPM_BUTTON_STEP: f32 = 1.0;
/// BPM change per logical pixel dragged horizontally on `BpmDisplay`.
const BPM_DRAG_SCALE: f32 = 0.5;
/// Minimum horizontal cursor delta (px) before applying a BPM drag step.
const BPM_DRAG_EPSILON_PX: f32 = 0.001;

/// Bundles mutable BPM drag and state references for [`handle_bpm_drag_interaction`].
struct BpmDragContext<'a, 'w> {
    active_drag: &'a mut Option<Entity>,
    last_cursor_x: &'a mut f32,
    transport: &'a mut ResMut<'w, Transport>,
    tonarack_state: Option<&'a mut TonaRackState>,
}

fn sync_timeline_playing_state(tonarack_state: Option<&mut TonaRackState>, is_playing: bool) {
    let Some(state) = tonarack_state else {
        return;
    };
    if let Some(tl) = state.get_global_mut::<audio_engine::modules::timeline::TimelineState>() {
        if tl.playing != is_playing {
            tl.playing = is_playing;
        }
    } else {
        state.insert_global(Box::new(audio_engine::modules::timeline::TimelineState {
            playing: is_playing,
            ..Default::default()
        }));
    }
}

/// Handles `Play/Pause` and `Loop` transport button presses on `TopPanel`.
fn handle_transport_buttons(
    queries: &TopPanelQueries,
    transport: &mut Transport,
    tonarack_state: Option<&mut TonaRackState>,
) {
    if queries
        .play_pause_btn
        .iter()
        .any(|i| *i == Interaction::Pressed)
    {
        transport.is_playing = !transport.is_playing;
        sync_timeline_playing_state(tonarack_state, transport.is_playing);
    }

    if queries.loop_btn.iter().any(|i| *i == Interaction::Pressed) {
        transport.loop_enabled = !transport.loop_enabled;
        if transport.loop_enabled && transport.loop_end <= transport.loop_start {
            transport.loop_start = 0.0;
            transport.loop_end = DEFAULT_FOUR_BAR_LOOP_BEATS;
        }
    }
}

/// Persists the live BPM into `GlobalSettings` inside [`TonaRackState`] so subsequent
/// unrelated state edits never revert BPM via `sync_global_settings`.
fn sync_bpm_to_state(state: &mut TonaRackState, bpm: f32) {
    if let Some(settings) = state.get_global_mut::<GlobalSettings>() {
        if (settings.bpm - bpm).abs() > f32::EPSILON {
            settings.bpm = bpm;
        }
    } else {
        state.insert_global(Box::new(GlobalSettings {
            bpm,
            ..Default::default()
        }));
    }
}

/// Handles BPM drag interaction, button-based BPM changes, and `Transport` -> `BpmDisplay` sync.
fn handle_bpm_drag_interaction(
    queries: &mut TopPanelQueries,
    window_query: &Query<&Window, With<bevy::window::PrimaryWindow>>,
    mouse_input: &ButtonInput<MouseButton>,
    ctx: &mut BpmDragContext<'_, '_>,
) {
    let mut bpm_changed = false;
    let mut bpm_delta = 0.0;

    for interaction in &queries.bpm_dec_query {
        if *interaction == Interaction::Pressed {
            bpm_delta -= BPM_BUTTON_STEP;
            bpm_changed = true;
        }
    }

    for interaction in &queries.bpm_inc_query {
        if *interaction == Interaction::Pressed {
            bpm_delta += BPM_BUTTON_STEP;
            bpm_changed = true;
        }
    }

    let current_cursor_x = if let Some(window) = window_query.iter().next()
        && let Some(pos) = window.cursor_position()
    {
        pos.x
    } else {
        *ctx.last_cursor_x
    };

    if ctx.active_drag.is_none() {
        for (entity, interaction, _) in &queries.bpm_display_query {
            if *interaction == Interaction::Pressed {
                *ctx.active_drag = Some(entity);
                *ctx.last_cursor_x = current_cursor_x;
            }
        }
    }

    let mut applied_bpm_change = false;

    if let Some(entity) = *ctx.active_drag {
        if mouse_input.pressed(MouseButton::Left) {
            let delta = current_cursor_x - *ctx.last_cursor_x;
            *ctx.last_cursor_x = current_cursor_x;

            if delta.abs() > BPM_DRAG_EPSILON_PX {
                bpm_delta += delta * BPM_DRAG_SCALE;
                bpm_changed = true;
            }

            if bpm_changed {
                ctx.transport.bpm =
                    (ctx.transport.bpm + bpm_delta).clamp(MIN_TRANSPORT_BPM, MAX_TRANSPORT_BPM);
                applied_bpm_change = true;
                bpm_changed = false;
                bpm_delta = 0.0;
            }

            if let Ok((_, _, mut text)) = queries.bpm_display_query.get_mut(entity) {
                let formatted = format!("{:.1}", ctx.transport.bpm);
                if **text != formatted {
                    text.0 = formatted;
                }
            }
        } else {
            *ctx.active_drag = None;
        }
    }

    if bpm_changed {
        ctx.transport.bpm =
            (ctx.transport.bpm + bpm_delta).clamp(MIN_TRANSPORT_BPM, MAX_TRANSPORT_BPM);
        applied_bpm_change = true;
    }

    if applied_bpm_change && let Some(state) = ctx.tonarack_state.as_mut() {
        sync_bpm_to_state(state, ctx.transport.bpm);
    }

    if applied_bpm_change || ctx.transport.is_changed() {
        let formatted = format!("{:.1}", ctx.transport.bpm);
        for (_, _, mut text) in &mut queries.bpm_display_query {
            if **text != formatted {
                text.0.clone_from(&formatted);
            }
        }
    }
}

/// Toggles a menu's display between `None` and `Flex`.
const fn toggle_menu_display(style: &mut Node) {
    style.display = match style.display {
        Display::None => Display::Flex,
        _ => Display::None,
    };
}

/// Executes a selection-based action chosen from `EditMenu` if its precondition holds.
fn execute_edit_menu_selection_action(world: &mut World, action: EditMenuSelectionAction) {
    use crate::{
        audio::graph::NodeId,
        ui::{
            selection_tools::{
                execute_group_selected_nodes, execute_remove_selected_nodes,
                execute_ungroup_selected_nodes, open_replace_selected_modal,
            },
            widgets::{Selected, node::NodeViewport},
        },
    };
    match action {
        EditMenuSelectionAction::SelectAll => {
            let nodes: Vec<Entity> = world
                .query_filtered::<Entity, With<NodeViewport>>()
                .iter(world)
                .collect();
            if nodes.is_empty() {
                return;
            }
            for ent in nodes {
                world.entity_mut(ent).insert(Selected);
            }
            close_top_panel_dropdowns(world);
        }
        EditMenuSelectionAction::Group => {
            let sel_ids: Vec<NodeId> = world
                .query_filtered::<&NodeId, (With<Selected>, With<NodeViewport>)>()
                .iter(world)
                .copied()
                .collect();
            if sel_ids.len() < 2 {
                return;
            }
            close_top_panel_dropdowns(world);
            execute_group_selected_nodes(world);
        }
        EditMenuSelectionAction::Ungroup => {
            let sel_ids: Vec<NodeId> = world
                .query_filtered::<&NodeId, (With<Selected>, With<NodeViewport>)>()
                .iter(world)
                .copied()
                .collect();
            let any_grouped = world.get_resource::<TonaRackState>().is_some_and(|st| {
                sel_ids
                    .iter()
                    .any(|nid| st.nodes.get(&nid.0).and_then(|nd| nd.group_id).is_some())
            });
            if !any_grouped {
                return;
            }
            close_top_panel_dropdowns(world);
            execute_ungroup_selected_nodes(world);
        }
        EditMenuSelectionAction::Replace => {
            let has_sel = world
                .query_filtered::<Entity, (With<Selected>, With<NodeViewport>)>()
                .iter(world)
                .next()
                .is_some();
            if !has_sel {
                return;
            }
            close_other_modals_world(world);
            open_replace_selected_modal(world);
        }
        EditMenuSelectionAction::Delete => {
            let has_sel = world
                .query_filtered::<Entity, (With<Selected>, With<NodeViewport>)>()
                .iter(world)
                .next()
                .is_some();
            if !has_sel {
                return;
            }
            close_top_panel_dropdowns(world);
            execute_remove_selected_nodes(world);
        }
    }
}

/// Handles undo/redo and batch selection edit menu item interactions.
fn handle_edit_menu_items(
    queries: &mut TopPanelQueries,
    undo_stack: Option<&crate::ui::undo::UndoStack>,
    undo_events: &mut MessageWriter<crate::ui::undo::UndoEvent>,
    redo_events: &mut MessageWriter<crate::ui::undo::RedoEvent>,
    commands: &mut Commands,
) {
    let can_undo = undo_stack.is_none_or(crate::ui::undo::UndoStack::can_undo);
    let can_redo = undo_stack.is_none_or(crate::ui::undo::UndoStack::can_redo);

    if can_undo
        && queries
            .undo_query
            .iter()
            .any(|i| *i == Interaction::Pressed)
    {
        info!("Undo Pressed");
        undo_events.write(crate::ui::undo::UndoEvent);
        close_file_menu(queries);
    }

    if can_redo
        && queries
            .redo_query
            .iter()
            .any(|i| *i == Interaction::Pressed)
    {
        info!("Redo Pressed");
        redo_events.write(crate::ui::undo::RedoEvent);
        close_file_menu(queries);
    }

    for (inter, &action) in &queries.edit_selection_query {
        if *inter == Interaction::Pressed {
            commands.queue(move |world: &mut World| {
                execute_edit_menu_selection_action(world, action);
            });
            break;
        }
    }
}

/// Handles the top-bar `Select` (`CanvasToolMode`), `Cables` (`CableViewMode`), and `Theme` (`WorkspaceThemeMode`) buttons.
fn handle_workspace_mode_buttons(queries: &mut TopPanelQueries, commands: &mut Commands) {
    let toggle_select = queries
        .select_tool_btn
        .iter()
        .any(|i| *i == Interaction::Pressed);
    let cycle_cables = queries
        .cable_mode_btn
        .iter()
        .any(|i| *i == Interaction::Pressed);
    let toggle_theme = queries
        .theme_toggle_btn
        .iter()
        .any(|i| *i == Interaction::Pressed);
    if !toggle_select && !cycle_cables && !toggle_theme {
        return;
    }
    close_file_menu(queries);
    commands.queue(move |world: &mut World| {
        if toggle_select {
            let next = CanvasToolMode::resolve(world.get_resource::<CanvasToolMode>()).toggled();
            world.insert_resource(next);
        }
        if cycle_cables {
            let next = CableViewMode::resolve(world.get_resource::<CableViewMode>()).cycled();
            world.insert_resource(next);
        }
        if toggle_theme {
            let next =
                WorkspaceThemeMode::resolve(world.get_resource::<WorkspaceThemeMode>()).toggled();
            world.insert_resource(next);
            next.persist();
        }
    });
}

/// Handles the `+ Module` top-bar button and `Edit > + Add Module` menu item.
fn handle_add_module_menu(
    queries: &mut TopPanelQueries,
    commands: &mut Commands,
    window_query: &Query<&Window, With<bevy::window::PrimaryWindow>>,
) {
    let pressed = queries
        .add_module_btn
        .iter()
        .any(|i| i.is_changed() && *i == Interaction::Pressed);
    if !pressed {
        return;
    }

    close_file_menu(queries);

    let screen_center = window_query
        .iter()
        .next()
        .map_or(FALLBACK_SCREEN_CENTER, |w| {
            Vec2::new(w.width() * 0.5, w.height() * 0.5)
        });

    commands.queue(move |world: &mut World| {
        let was_open = world
            .get_resource::<crate::ui::context_menu::ContextMenuState>()
            .is_some_and(|s| s.is_open);
        if !was_open {
            close_other_modals_world(world);
        }
        let zoom = world
            .get_resource::<crate::ui::interaction::InteractionState>()
            .map_or(1.0, |s| s.zoom_level.max(MIN_SPAWN_ZOOM));
        let mut world_pan = Vec2::ZERO;
        let mut world_q =
            world.query_filtered::<&Node, With<crate::ui::editor::GraphEditorWorld>>();
        if let Some(node) = world_q.iter(world).next() {
            let lx = match node.left {
                Val::Px(v) => v,
                _ => 0.0,
            };
            let ty = match node.top {
                Val::Px(v) => v,
                _ => 0.0,
            };
            world_pan = Vec2::new(lx, ty);
        }
        let spawn_world_pos = screen_center / zoom - world_pan;

        if let Some(mut state) =
            world.get_resource_mut::<crate::ui::context_menu::ContextMenuState>()
        {
            state.is_open = !was_open;
            state.position = screen_center;
            state.world_position = spawn_world_pos;
            state.context = crate::ui::context_menu::MenuContext::Global;
            state.search_query.clear();
        }
    });
}

/// Toggles the Preset Library browser modal open/closed without stacking duplicate overlays.
fn handle_presets_menu(
    queries: &mut TopPanelQueries,
    commands: &mut Commands,
    overlay_cam_query: &Query<Entity, With<crate::ui::editor::OverlayCamera>>,
    existing_modals: &Query<Entity, With<crate::ui::library_browser::LibraryBrowserModal>>,
    children_query: &Query<&Children>,
    asset_server: Option<&Res<AssetServer>>,
) {
    let pressed = queries
        .presets_menu_btn
        .iter()
        .any(|i| i.is_changed() && *i == Interaction::Pressed);
    if !pressed {
        return;
    }
    close_file_menu(queries);

    let mut closed_existing = false;
    for modal_entity in existing_modals.iter() {
        crate::ui::library::commands_despawn_recursive(modal_entity, commands, children_query);
        closed_existing = true;
    }
    if closed_existing {
        return;
    }

    if let Some(overlay_cam) = overlay_cam_query.iter().next()
        && let Some(asset_server) = asset_server.as_ref()
    {
        commands.queue(close_other_modals_world);
        crate::ui::library_browser::spawn_library_browser_modal(
            commands,
            asset_server,
            overlay_cam,
        );
    }
}

fn reset_clear_confirm_if_closed(
    queries: &mut TopPanelQueries,
    clear_confirm: &mut ClearConfirmState,
    ink_primary: Color,
) {
    let file_open = queries
        .file_menu
        .iter()
        .any(|(style, _)| style.display != Display::None);
    if !file_open && clear_confirm.pending_since.is_some() {
        clear_confirm.pending_since = None;
        for (mut text, mut color) in &mut queries.clear_text_query {
            if **text != "New Patch" {
                **text = "New Patch".to_string();
            }
            if color.0 != ink_primary {
                color.0 = ink_primary;
            }
        }
    }
}

/// Closes menus when the user clicks or taps outside both the menu and its toggle button.
fn close_menus_on_outside_click(queries: &mut TopPanelQueries) {
    if queries
        .menu_entry_interactions
        .iter()
        .any(|i| *i == Interaction::Pressed)
        || queries
            .add_module_btn
            .iter()
            .any(|i| *i == Interaction::Pressed)
    {
        return;
    }

    for (style_opt, btn_res) in [
        (
            queries.file_menu.iter_mut().next(),
            queries.file_menu_btn.single(),
        ),
        (
            queries.edit_menu.iter_mut().next(),
            queries.edit_menu_btn.single(),
        ),
    ] {
        if let (Some((mut style, menu_inter)), Ok(btn_inter)) = (style_opt, btn_res)
            && style.display == Display::Flex
            && !matches!(*menu_inter, Interaction::Pressed | Interaction::Hovered)
            && !matches!(*btn_inter, Interaction::Pressed | Interaction::Hovered)
        {
            style.display = Display::None;
        }
    }
}

/// Handles interactions with `TopPanel` transport, dropdown menu, and BPM controls.
pub fn handle_top_panel_interactions(mut params: TopPanelParams) {
    // File menu toggle (mutually exclusive with Edit menu)
    let file_btn_pressed = params
        .queries
        .file_menu_btn
        .iter()
        .any(|i| i.is_changed() && *i == Interaction::Pressed);
    if file_btn_pressed && let Some((mut style, _)) = params.queries.file_menu.iter_mut().next() {
        toggle_menu_display(&mut style);
        if style.display == Display::Flex
            && let Some((mut edit_style, _)) = params.queries.edit_menu.iter_mut().next()
        {
            edit_style.display = Display::None;
        }
    }

    let ink_primary = WorkspaceThemeMode::resolve(params.theme_mode.as_deref())
        .palette()
        .ink_primary;
    let overlay_cam = params.overlay_cam_query.iter().next();
    handle_file_menu_items(
        &mut params.queries,
        &mut FileMenuContext {
            commands: &mut params.commands,
            overlay_cam,
            asset_server: params.asset_server.as_deref(),
            save_events: &mut params.save_events,
            collect_events: &mut params.collect_events,
            clear_events: &mut params.clear_events,
            export_events: &mut params.export_events,
            clear_confirm: &mut params.clear_confirm,
            ink_primary,
            time: &params.time,
        },
    );

    // Edit menu toggle (mutually exclusive with File menu)
    let edit_btn_pressed = params
        .queries
        .edit_menu_btn
        .iter()
        .any(|i| i.is_changed() && *i == Interaction::Pressed);
    if edit_btn_pressed && let Some((mut style, _)) = params.queries.edit_menu.iter_mut().next() {
        toggle_menu_display(&mut style);
        if style.display == Display::Flex
            && let Some((mut file_style, _)) = params.queries.file_menu.iter_mut().next()
        {
            file_style.display = Display::None;
        }
    }

    handle_transport_buttons(
        &params.queries,
        &mut params.transport,
        params.tonarack_state.as_deref_mut(),
    );
    handle_edit_menu_items(
        &mut params.queries,
        params.undo_stack.as_deref(),
        &mut params.undo_events,
        &mut params.redo_events,
        &mut params.commands,
    );
    handle_workspace_mode_buttons(&mut params.queries, &mut params.commands);
    handle_add_module_menu(
        &mut params.queries,
        &mut params.commands,
        &params.window_query,
    );
    handle_presets_menu(
        &mut params.queries,
        &mut params.commands,
        &params.overlay_cam_query,
        &params.existing_library_modal,
        &params.children_query,
        params.asset_server.as_ref(),
    );

    handle_bpm_drag_interaction(
        &mut params.queries,
        &params.window_query,
        &params.mouse_input,
        &mut BpmDragContext {
            active_drag: &mut params.active_drag,
            last_cursor_x: &mut params.last_cursor_x,
            transport: &mut params.transport,
            tonarack_state: params.tonarack_state.as_deref_mut(),
        },
    );

    let esc_pressed = params
        .keyboard
        .as_deref()
        .is_some_and(|kb| kb.just_pressed(KeyCode::Escape));
    let any_dropdown_open = params
        .queries
        .file_menu
        .iter()
        .any(|(s, _)| s.display != Display::None)
        || params
            .queries
            .edit_menu
            .iter()
            .any(|(s, _)| s.display != Display::None);
    if esc_pressed && any_dropdown_open {
        close_file_menu(&mut params.queries);
        if let Some(ref mut latch) = params.escape_latch {
            latch.consume();
        }
    }

    let outside_press = params
        .mouse_input
        .any_just_pressed([MouseButton::Left, MouseButton::Right])
        || params
            .touches
            .as_deref()
            .is_some_and(Touches::any_just_pressed);
    if outside_press {
        close_menus_on_outside_click(&mut params.queries);
    }
    reset_clear_confirm_if_closed(&mut params.queries, &mut params.clear_confirm, ink_primary);
}
