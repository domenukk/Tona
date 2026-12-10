use std::collections::HashMap;

use bevy::{ecs::system::SystemParam, prelude::*};

use crate::{
    audio::graph::{AudioGraph, NodeId},
    core::{module::ModuleTypeComponent, state::TonaRackState},
    ui::{
        context_menu::ContextMenuState,
        editor::{GraphEditorWorld, GraphWorldEntity},
        interaction::{InteractionMode, InteractionState, params::ModalOverlayFilter},
        library_browser::LibrarySearchFocus,
        undo::{RemoveConnectionCommand, RemoveNodeCommand, UndoStack},
        widgets::{Selected, cables_3d::Cable3d, node::NodeViewport},
    },
};

/// Modifier key turning left-drag into canvas pan; its bound action fires only on drag-free release.
pub const CANVAS_PAN_MODIFIER_KEY: KeyCode = KeyCode::Space;

/// Whether the current hold of [`CANVAS_PAN_MODIFIER_KEY`] was consumed by a pointer drag.
#[derive(Default, Debug)]
struct PanModifierHold {
    used_for_drag: bool,
}

/// Number of available UI themes cycled by `Action::ToggleTheme` (`Light`, `Dark`).
const THEME_CYCLE_COUNT: usize = 2;

/// Per-frame latch preventing a single `Escape` press from dismissing multiple stacked overlays
/// or simultaneously closing an overlay and clearing canvas node selection.
#[derive(Resource, Default, Debug)]
pub struct EscapeKeyLatch {
    consumed_this_frame: bool,
}

impl EscapeKeyLatch {
    /// Marks `Escape` as already handled by a higher-priority overlay during the current frame.
    pub const fn consume(&mut self) {
        self.consumed_this_frame = true;
    }

    /// Returns `true` if a higher-priority system already consumed `Escape` this frame.
    #[must_use]
    pub const fn is_consumed(&self) -> bool {
        self.consumed_this_frame
    }
}

fn reset_escape_key_latch(mut latch: ResMut<EscapeKeyLatch>) {
    latch.consumed_this_frame = false;
}

#[cfg(feature = "std")]
type DropdownMenuGuardQuery<'w, 's> = Query<
    'w,
    's,
    &'static Node,
    (
        Or<(
            With<crate::ui::top_panel::FileMenu>,
            With<crate::ui::top_panel::EditMenu>,
        )>,
        Without<GraphEditorWorld>,
        Without<NodeViewport>,
        Without<crate::ui::file_browser::FileBrowserPanel>,
    ),
>;

/// Detects focused text inputs, active numeric direct-entry controls, or open modal overlays
/// without borrowing [`crate::ui::top_panel::BpmDirectEditState`] (for systems that mutate BPM edit state).
#[derive(SystemParam)]
pub struct NonBpmTextInputOrModalGuard<'w, 's> {
    pub focus_manager: Option<Res<'w, vut::focus::FocusManager>>,
    pub text_inputs: Query<
        'w,
        's,
        Option<&'static InheritedVisibility>,
        With<vut::widgets::text_input::TextInputState>,
    >,
    pub direct_entries: Query<'w, 's, &'static vut::widgets::input_control::DirectNumericEntry>,
    pub library_focus: Query<'w, 's, &'static LibrarySearchFocus>,
    pub context_menu: Option<Res<'w, ContextMenuState>>,
    pub modals: Query<'w, 's, (), ModalOverlayFilter>,
    #[cfg(feature = "std")]
    pub dropdown_menus: DropdownMenuGuardQuery<'w, 's>,
}

impl std::fmt::Debug for NonBpmTextInputOrModalGuard<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NonBpmTextInputOrModalGuard")
            .finish_non_exhaustive()
    }
}

impl NonBpmTextInputOrModalGuard<'_, '_> {
    fn has_visible_focused_text_input(&self) -> bool {
        let Some(ent) = self.focus_manager.as_ref().and_then(|fm| fm.focused_entity) else {
            return false;
        };
        match self.text_inputs.get(ent) {
            Ok(vis) => vis.is_none_or(|v| v.get()),
            Err(err) => {
                trace!("Focused entity {ent:?} is not a TextInputState: {err}");
                false
            }
        }
    }

    /// Returns `true` when either top-bar dropdown (`FileMenu` or `EditMenu`) is open.
    #[must_use]
    pub fn has_open_dropdown_menu(&self) -> bool {
        #[cfg(feature = "std")]
        {
            self.dropdown_menus
                .iter()
                .any(|node| node.display != Display::None)
        }
        #[cfg(not(feature = "std"))]
        {
            false
        }
    }

    /// Returns `true` when typing focus sits in a text field, numeric entry, search bar, dropdown, context menu, or modal.
    #[must_use]
    pub fn is_blocking_shortcuts(&self) -> bool {
        if self.context_menu.as_ref().is_some_and(|cm| cm.is_open) {
            return true;
        }
        if !self.modals.is_empty() {
            return true;
        }
        if self.has_open_dropdown_menu() {
            return true;
        }
        if self.library_focus.iter().any(|lf| lf.0) {
            return true;
        }
        if vut::widgets::input_control::is_any_direct_numeric_entry_active(&self.direct_entries) {
            return true;
        }
        self.has_visible_focused_text_input()
    }

    /// Returns `true` when focus sits strictly inside an editable text field or numeric direct-entry badge.
    #[must_use]
    pub fn is_typing_in_text_input(&self) -> bool {
        if self.context_menu.as_ref().is_some_and(|cm| {
            cm.is_open
                && matches!(
                    cm.context,
                    crate::ui::context_menu::MenuContext::Global
                        | crate::ui::context_menu::MenuContext::ReplaceSelected { .. }
                )
        }) {
            return true;
        }
        if self.library_focus.iter().any(|lf| lf.0) {
            return true;
        }
        if vut::widgets::input_control::is_any_direct_numeric_entry_active(&self.direct_entries) {
            return true;
        }
        self.has_visible_focused_text_input()
    }
}

/// Detects focused text inputs, active numeric direct-entry controls, BPM typing, or open modal overlays.
#[derive(SystemParam)]
pub struct TextInputOrModalGuard<'w, 's> {
    pub inner: NonBpmTextInputOrModalGuard<'w, 's>,
    pub bpm_edit: Option<Res<'w, crate::ui::top_panel::BpmDirectEditState>>,
}

impl<'w, 's> std::ops::Deref for TextInputOrModalGuard<'w, 's> {
    type Target = NonBpmTextInputOrModalGuard<'w, 's>;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl std::fmt::Debug for TextInputOrModalGuard<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextInputOrModalGuard")
            .finish_non_exhaustive()
    }
}

impl TextInputOrModalGuard<'_, '_> {
    /// Returns `true` when typing focus sits in a text field, numeric entry, BPM box, search bar, context menu, or modal.
    #[must_use]
    pub fn is_blocking_shortcuts(&self) -> bool {
        self.bpm_edit.as_deref().is_some_and(|b| b.editing) || self.inner.is_blocking_shortcuts()
    }

    /// Returns `true` when focus sits strictly inside an editable text field or numeric direct-entry badge.
    #[must_use]
    pub fn is_typing_in_text_input(&self) -> bool {
        self.bpm_edit.as_deref().is_some_and(|b| b.editing) || self.inner.is_typing_in_text_input()
    }
}

/// User-facing actions that can be bound to keyboard shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
pub enum Action {
    /// Undo the last edit (default: Ctrl+Z).
    Undo,
    /// Redo the last undone edit (default: Ctrl+Y).
    Redo,
    /// Save the current project to disk (default: Ctrl+S).
    SaveProject,
    /// Open/load a project from disk (default: Ctrl+O).
    LoadProject,
    /// Toggle the command palette overlay (default: Ctrl+P).
    ToggleCommandPalette,
    /// Cycle through available UI themes (default: Ctrl+T).
    ToggleTheme,
    /// Toggle transport play/pause (default: Space).
    PlayPause,
    /// Toggle transport recording (default: Ctrl+R).
    Record,
}

#[derive(Resource, Debug)]
pub struct KeybindingManager {
    pub bindings: HashMap<Action, KeyChord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeyChord {
    pub key: KeyCode,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Default for KeybindingManager {
    fn default() -> Self {
        let mut bindings = HashMap::new();
        bindings.insert(
            Action::Undo,
            KeyChord {
                key: KeyCode::KeyZ,
                ctrl: true,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            Action::Redo,
            KeyChord {
                key: KeyCode::KeyY,
                ctrl: true,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            Action::SaveProject,
            KeyChord {
                key: KeyCode::KeyS,
                ctrl: true,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            Action::LoadProject,
            KeyChord {
                key: KeyCode::KeyO,
                ctrl: true,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            Action::ToggleCommandPalette,
            KeyChord {
                key: KeyCode::KeyP,
                ctrl: true,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            Action::ToggleTheme,
            KeyChord {
                key: KeyCode::KeyT,
                ctrl: true,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            Action::PlayPause,
            KeyChord {
                key: KeyCode::Space,
                ctrl: false,
                shift: false,
                alt: false,
            },
        );
        bindings.insert(
            Action::Record,
            KeyChord {
                key: KeyCode::KeyR,
                ctrl: true,
                shift: false,
                alt: false,
            },
        );
        Self { bindings }
    }
}

#[derive(Event, Component, Debug, Clone, Copy)]
pub struct ActionEvent(pub Action);

impl bevy::ecs::message::Message for ActionEvent {}

#[derive(Resource, Default, Debug)]
pub struct ThemeToggleState {
    pub current_index: usize,
}

#[derive(Resource, Default, Debug)]
pub struct CommandPaletteState {
    pub entity: Option<Entity>,
}

/// Fallback horizontal screen center (logical px) when opening the command palette without a window.
const DEFAULT_PALETTE_CENTER_X_PX: f32 = 500.0;
/// Fallback vertical screen center (logical px) when opening the command palette without a window.
const DEFAULT_PALETTE_CENTER_Y_PX: f32 = 320.0;
/// Minimum zoom factor used when computing command palette spawn coordinates.
const MIN_PALETTE_ZOOM: f32 = 0.1;

#[derive(Debug)]
pub struct KeybindingsPlugin;

impl Plugin for KeybindingsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<KeybindingManager>()
            .init_resource::<ThemeToggleState>()
            .init_resource::<CommandPaletteState>()
            .init_resource::<EscapeKeyLatch>()
            .add_message::<ActionEvent>()
            .add_systems(PreUpdate, reset_escape_key_latch)
            .add_systems(
                Update,
                dismiss_stale_direct_entry_and_knob_focus
                    .before(
                        vut::widgets::input_control::handle_fader_and_encoder_keyboard_and_direct_entry,
                    )
                    .before(handle_keybindings),
            )
            .add_systems(
                Update,
                (
                    handle_keybindings,
                    (
                        handle_graph_edit_shortcuts,
                        handle_theme_toggle,
                        handle_command_palette,
                        handle_transport_actions,
                    ),
                )
                    .chain(),
            );
    }
}

type DirectEntryDismissQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut vut::widgets::input_control::DirectNumericEntry,
        Option<&'static vut::Interaction>,
        Option<&'static ComputedNode>,
        Option<&'static UiGlobalTransform>,
    ),
>;

#[derive(SystemParam)]
struct StaleDirectEntryParams<'w, 's> {
    focus_manager: Option<ResMut<'w, vut::focus::FocusManager>>,
    context_menu: Option<Res<'w, ContextMenuState>>,
    modals: Query<'w, 's, (), ModalOverlayFilter>,
    #[cfg(feature = "std")]
    dropdown_menus: DropdownMenuGuardQuery<'w, 's>,
    mouse: Option<Res<'w, ButtonInput<MouseButton>>>,
    touches: Option<Res<'w, Touches>>,
    windows: Query<'w, 's, &'static Window, With<bevy::window::PrimaryWindow>>,
    direct_entries: DirectEntryDismissQuery<'w, 's>,
}

fn pointer_hits_control(
    point_logical: Vec2,
    window_scale_factor: f32,
    computed: Option<&ComputedNode>,
    ui_tf: Option<&UiGlobalTransform>,
) -> bool {
    let (Some(cn), Some(tf)) = (computed, ui_tf) else {
        return false;
    };
    let half_phys = cn.size() * 0.5;
    if half_phys.x <= 0.0 || half_phys.y <= 0.0 {
        return false;
    }
    let point_phys = point_logical * window_scale_factor.max(f32::EPSILON);
    tf.try_inverse().is_some_and(|inv| {
        let local = inv.transform_point2(point_phys).abs();
        local.x <= half_phys.x && local.y <= half_phys.y
    })
}

/// Clears focused knob/fader [`vut::widgets::input_control::DirectNumericEntry`] state whenever
/// a modal overlay opens or the user clicks/taps outside the control, preventing modal `Enter` or
/// digit typing from leaking into a background encoder and keeping `Ctrl+Z`/`Space` responsive.
fn dismiss_stale_direct_entry_and_knob_focus(mut params: StaleDirectEntryParams) {
    #[cfg(feature = "std")]
    let dropdown_open = params
        .dropdown_menus
        .iter()
        .any(|node| node.display != Display::None);
    #[cfg(not(feature = "std"))]
    let dropdown_open = false;
    let overlay_open = params.context_menu.as_deref().is_some_and(|cm| cm.is_open)
        || !params.modals.is_empty()
        || dropdown_open;
    let mouse_just_pressed = params
        .mouse
        .as_deref()
        .is_some_and(|m| m.any_just_pressed([MouseButton::Left, MouseButton::Right]));
    let touch_just_pressed = params
        .touches
        .as_deref()
        .is_some_and(Touches::any_just_pressed);
    if !overlay_open && !mouse_just_pressed && !touch_just_pressed {
        return;
    }

    let primary_win = params.windows.iter().next();
    let win_scale = primary_win.map_or(1.0, Window::scale_factor);
    let mut press_points: Vec<Vec2> = Vec::new();
    if mouse_just_pressed && let Some(pos) = primary_win.and_then(Window::cursor_position) {
        press_points.push(pos);
    }
    if let Some(touches) = params.touches.as_deref() {
        for touch in touches.iter_just_pressed() {
            press_points.push(touch.position());
        }
        for touch in touches.iter_just_released() {
            press_points.push(touch.position());
        }
    }

    let focus_just_assigned = params
        .focus_manager
        .as_ref()
        .is_some_and(DetectChanges::is_changed);
    let focused_ent = params
        .focus_manager
        .as_deref()
        .and_then(|fm| fm.focused_entity);
    let mut clear_focus = false;

    for (entity, mut entry, interaction, computed, ui_tf) in &mut params.direct_entries {
        let pointer_on_self = matches!(
            interaction,
            Some(vut::Interaction::Pressed | vut::Interaction::Hovered)
        ) || press_points
            .iter()
            .any(|&pt| pointer_hits_control(pt, win_scale, computed, ui_tf));
        let just_focused_self = focus_just_assigned && focused_ent == Some(entity);
        if !overlay_open && (pointer_on_self || entry.is_changed() || just_focused_self) {
            continue;
        }
        if entry.as_ref().active {
            let e = entry.as_mut();
            e.active = false;
            e.buffer.clear();
        }
        if focused_ent == Some(entity) {
            clear_focus = true;
        }
    }

    if clear_focus && let Some(ref mut fm) = params.focus_manager {
        fm.focused_entity = None;
    }
}

/// Handles `PlayPause` and `Record` actions by toggling the transport state and syncing
/// `TimelineState` inside [`TonaRackState`].
fn handle_transport_actions(
    mut action_events: MessageReader<ActionEvent>,
    mut transport: ResMut<crate::audio::music::Transport>,
    mut tonarack_state: Option<ResMut<TonaRackState>>,
) {
    for event in action_events.read() {
        match event.0 {
            Action::PlayPause => {
                transport.is_playing = !transport.is_playing;
                if let Some(ref mut state) = tonarack_state {
                    if let Some(timeline) =
                        state.get_global_mut::<audio_engine::modules::timeline::TimelineState>()
                    {
                        timeline.playing = transport.is_playing;
                    } else {
                        state.insert_global(Box::new(
                            audio_engine::modules::timeline::TimelineState {
                                playing: transport.is_playing,
                                ..Default::default()
                            },
                        ));
                    }
                }
                info!(
                    "Transport play/pause toggled: playing={}",
                    transport.is_playing
                );
            }
            Action::Record => {
                transport.is_recording = !transport.is_recording;
                if let Some(ref mut state) = tonarack_state
                    && let Some(timeline) =
                        state.get_global_mut::<audio_engine::modules::timeline::TimelineState>()
                {
                    timeline.is_recording = transport.is_recording;
                }
                info!(
                    "Transport record toggled: recording={}",
                    transport.is_recording
                );
            }
            _ => {}
        }
    }
}

fn handle_command_palette(
    mut commands: Commands,
    mut action_events: MessageReader<ActionEvent>,
    mut context_menu: Option<ResMut<ContextMenuState>>,
    interaction_state: Option<Res<InteractionState>>,
    window_query: Query<&Window, With<bevy::window::PrimaryWindow>>,
    world_query: Query<&Node, With<GraphEditorWorld>>,
) {
    for event in action_events.read() {
        if event.0 == Action::ToggleCommandPalette
            && let Some(ref mut menu_state) = context_menu
        {
            if menu_state.is_open {
                menu_state.is_open = false;
            } else {
                #[cfg(feature = "std")]
                commands.queue(crate::ui::top_panel::close_top_panel_dropdowns);
                let screen_center = window_query.iter().next().map_or(
                    Vec2::new(DEFAULT_PALETTE_CENTER_X_PX, DEFAULT_PALETTE_CENTER_Y_PX),
                    |w| Vec2::new(w.width() * 0.5, w.height() * 0.5),
                );
                let zoom = interaction_state
                    .as_ref()
                    .map_or(1.0, |s| s.zoom_level.max(MIN_PALETTE_ZOOM));
                let world_pan = world_query.iter().next().map_or(Vec2::ZERO, |node| {
                    let lx = match node.left {
                        Val::Px(v) => v,
                        _ => 0.0,
                    };
                    let ty = match node.top {
                        Val::Px(v) => v,
                        _ => 0.0,
                    };
                    Vec2::new(lx, ty)
                });
                menu_state.is_open = true;
                menu_state.position = screen_center;
                menu_state.world_position = screen_center / zoom - world_pan;
                menu_state.context = crate::ui::context_menu::MenuContext::Global;
            }
            menu_state.search_query.clear();
        }
    }
}

fn handle_theme_toggle(
    mut action_events: MessageReader<ActionEvent>,
    mut theme_state: ResMut<ThemeToggleState>,
    mut workspace_theme: Option<ResMut<crate::ui::theme::WorkspaceThemeMode>>,
) {
    for event in action_events.read() {
        if event.0 == Action::ToggleTheme {
            theme_state.current_index = (theme_state.current_index + 1) % THEME_CYCLE_COUNT;
            if let Some(ref mut mode) = workspace_theme {
                let next = mode.toggled();
                **mode = next;
                next.persist();
            }
        }
    }
}

fn handle_keybindings(
    keyboard: Res<ButtonInput<KeyCode>>,
    manager: Res<KeybindingManager>,
    guard: TextInputOrModalGuard,
    mouse: Option<Res<ButtonInput<MouseButton>>>,
    mut pan_hold: Local<PanModifierHold>,
    mut action_events: MessageWriter<ActionEvent>,
) {
    if keyboard.just_pressed(CANVAS_PAN_MODIFIER_KEY) {
        pan_hold.used_for_drag = false;
    }
    if keyboard.pressed(CANVAS_PAN_MODIFIER_KEY)
        && mouse
            .as_ref()
            .is_some_and(|m| m.any_pressed([MouseButton::Left, MouseButton::Middle]))
    {
        pan_hold.used_for_drag = true;
    }
    let blocking = guard.is_blocking_shortcuts();
    let only_context_menu_open = blocking
        && guard.context_menu.as_ref().is_some_and(|cm| cm.is_open)
        && guard.modals.is_empty()
        && !guard.has_open_dropdown_menu()
        && !guard.library_focus.iter().any(|lf| lf.0)
        && !guard.has_visible_focused_text_input()
        && !vut::widgets::input_control::is_any_direct_numeric_entry_active(&guard.direct_entries);
    if blocking && !only_context_menu_open {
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

    for (action, chord) in &manager.bindings {
        if matches!(action, Action::Undo | Action::Redo) {
            continue;
        }
        if blocking && *action != Action::ToggleCommandPalette {
            continue;
        }
        let triggered = if chord.key == CANVAS_PAN_MODIFIER_KEY {
            keyboard.just_released(chord.key) && !pan_hold.used_for_drag
        } else {
            keyboard.just_pressed(chord.key)
        };
        if ctrl == chord.ctrl && shift == chord.shift && alt == chord.alt && triggered {
            action_events.write(ActionEvent(*action));
        }
    }

    // Also allow `Alt+T` for `ToggleTheme` so browser-reserved `Ctrl+T` (new tab) works cleanly on WASM.
    if !ctrl && !shift && alt && keyboard.just_pressed(KeyCode::KeyT) {
        action_events.write(ActionEvent(Action::ToggleTheme));
    }
}

type SelectedNodeViewportQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static NodeId,
        Option<&'static ModuleTypeComponent>,
    ),
    (With<Selected>, With<NodeViewport>),
>;

#[derive(SystemParam)]
struct GraphEditShortcutParams<'w, 's> {
    commands: Commands<'w, 's>,
    keyboard: Res<'w, ButtonInput<KeyCode>>,
    guard: TextInputOrModalGuard<'w, 's>,
    escape_latch: Option<ResMut<'w, EscapeKeyLatch>>,
    interaction_state: Option<ResMut<'w, InteractionState>>,
    undo_stack: Option<Res<'w, UndoStack>>,
    audio_graph: Option<ResMut<'w, AudioGraph>>,
    tonarack_state: Option<ResMut<'w, TonaRackState>>,
    world_res: Option<Res<'w, GraphWorldEntity>>,
    world_q: Query<'w, 's, Entity, With<GraphEditorWorld>>,
    selected_nodes: SelectedNodeViewportQuery<'w, 's>,
    cables: Query<'w, 's, &'static Cable3d>,
    children_q: Query<'w, 's, &'static Children>,
}

/// Handles `Escape` (cancels active/pending wire drag) and `Delete`/`Backspace` (deletes selected
/// node(s) or `selected_wire` via `UndoStack`) whenever no text input or modal is active.
fn handle_graph_edit_shortcuts(mut params: GraphEditShortcutParams) {
    if params.guard.is_blocking_shortcuts() {
        return;
    }

    if params.keyboard.just_pressed(KeyCode::Escape)
        && !params
            .escape_latch
            .as_deref()
            .is_some_and(EscapeKeyLatch::is_consumed)
        && let Some(ref mut is) = params.interaction_state
        && matches!(
            is.mode,
            InteractionMode::WiringPending { .. } | InteractionMode::DraggingWire { .. }
        )
    {
        is.mode = InteractionMode::Idle;
        is.hovered_port = None;
        is.hovered_invalid_port = None;
        is.detached_port = None;
        is.drag_start_screen_pos = None;
        if let Some(ref mut latch) = params.escape_latch {
            latch.consume();
        }
        return;
    }

    let ctrl_or_alt = params.keyboard.any_pressed([
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
        KeyCode::AltLeft,
        KeyCode::AltRight,
    ]);
    let delete_pressed = !ctrl_or_alt
        && (params.keyboard.just_pressed(KeyCode::Delete)
            || params.keyboard.just_pressed(KeyCode::Backspace));
    if !delete_pressed {
        return;
    }

    let has_undo = params.undo_stack.is_some();
    let world_parent = params
        .world_res
        .as_ref()
        .map(|r| r.0)
        .or_else(|| params.world_q.iter().next());

    let targets: Vec<(Entity, NodeId, String)> = params
        .selected_nodes
        .iter()
        .map(|(ent, nid, mt)| {
            let name = mt
                .map(|c| c.0.clone())
                .or_else(|| {
                    params
                        .tonarack_state
                        .as_ref()
                        .and_then(|st| st.nodes.get(&nid.0))
                        .map(|nd| nd.state.module_name().to_string())
                })
                .unwrap_or_else(|| "Unknown".to_string());
            (ent, *nid, name)
        })
        .collect();

    if !targets.is_empty() {
        if let Some(ref mut is) = params.interaction_state
            && is
                .focused_node
                .is_some_and(|f| targets.iter().any(|(e, ..)| *e == f))
        {
            is.focused_node = None;
        }
        if has_undo {
            let batch_ids: Vec<NodeId> = targets.iter().map(|(_, nid, _)| *nid).collect();
            let cmd = if batch_ids.len() == 1 {
                let (_, nid, module_name) = targets.into_iter().next().unwrap();
                RemoveNodeCommand::new(nid, module_name, world_parent)
                    as Box<dyn crate::ui::undo::UndoCommand>
            } else {
                crate::ui::selection_tools::BatchRemoveNodesCommand::new(batch_ids, world_parent)
            };
            params.commands.queue(move |world: &mut World| {
                world.resource_scope(|world, mut stack: Mut<UndoStack>| {
                    stack.push(cmd, world);
                });
            });
        } else if let (Some(ref mut graph), Some(ref mut state)) =
            (params.audio_graph.as_mut(), params.tonarack_state.as_mut())
        {
            for (ent, nid, _) in targets {
                crate::ui::ui_actions::remove_node(
                    &mut params.commands,
                    graph,
                    state,
                    &nid,
                    Some(ent),
                    &params.children_q,
                );
            }
        }
        return;
    }

    // Otherwise delete the selected 3D cable if one is selected.
    let selected_wire = params
        .interaction_state
        .as_mut()
        .and_then(|is| is.selected_wire.take());
    if let Some(wire_entity) = selected_wire
        && let Ok(cable) = params.cables.get(wire_entity)
        && let (Some(sn), Some(sp), Some(tn), Some(tp)) = (
            cable.source_node,
            &cable.source_pin,
            cable.target_node,
            &cable.target_pin,
        )
    {
        if has_undo {
            let cmd = RemoveConnectionCommand::new(sn, sp.clone(), tn, tp.clone());
            params.commands.queue(move |world: &mut World| {
                world.resource_scope(|world, mut stack: Mut<UndoStack>| {
                    stack.push(cmd, world);
                });
            });
        } else if let (Some(ref mut graph), Some(ref mut state)) =
            (params.audio_graph.as_mut(), params.tonarack_state.as_mut())
        {
            crate::ui::ui_actions::remove_connection(graph, state, &sn, sp, &tn, tp);
        }
    }
}

#[cfg(test)]
mod tests;
