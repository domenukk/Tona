//! Floating window Z-order management, interactive resize handles, titlebar window chrome
//! (close/minimize/maximize), live dock-zone highlight previews, and keyboard window movement.

use bevy::{
    ecs::hierarchy::ChildSpawnerCommands,
    input::{ButtonState, keyboard::KeyboardInput},
    prelude::*,
};
use bevy_picking::prelude::{
    PointerClick, PointerDrag, PointerDragEnd, PointerDragStart, PointerPress,
};
use vut_core::{A11yRole, MIN_TOUCH_TARGET_PX};

use super::{
    manager::DockAreaState,
    window::{SubWindowBody, SubWindowDisplayMode, SubWindowHeader, SubWindowState},
};
use crate::{
    Button, Interaction,
    accessibility::A11yNode,
    focus::{FocusActivate, FocusManager, next_auto_tab_index},
    theme::{BorderRole, InkRole, RadiusRole, SurfaceRole, ThemedStyle},
    touch::TouchTargetMinimum,
};

const BASE_FLOATING_Z_INDEX: i32 = 100;
const RESIZE_HANDLE_THICKNESS_PX: f32 = 8.0;
const RESIZE_CORNER_SIZE_PX: f32 = 14.0;
const KEYBOARD_MOVE_STEP_PX: f32 = 12.0;

/// Global Z-index counter ensuring clicking or dragging a floating `SubWindow` raises it to top.
#[derive(Resource, Debug, Default)]
pub struct WindowZOrderManager {
    top_z: i32,
    active: Option<Entity>,
}

impl WindowZOrderManager {
    /// Allocates and returns the next highest floating window `ZIndex`.
    pub const fn next_z(&mut self) -> ZIndex {
        if self.top_z < BASE_FLOATING_Z_INDEX {
            self.top_z = BASE_FLOATING_Z_INDEX;
        }
        self.top_z = self.top_z.saturating_add(1);
        ZIndex(self.top_z)
    }

    /// Raises `window` to top only when it is not already the frontmost floating window.
    pub fn raise(&mut self, window: Entity) -> Option<ZIndex> {
        if self.active == Some(window) && self.top_z > BASE_FLOATING_Z_INDEX {
            return None;
        }
        self.active = Some(window);
        Some(self.next_z())
    }

    /// Currently frontmost floating window entity, if any.
    #[must_use]
    pub const fn active_window(&self) -> Option<Entity> {
        self.active
    }
}

/// Titlebar chrome button action for a [`super::window::SubWindow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubWindowAction {
    /// Collapse or expand the window body.
    Minimize,
    /// Toggle filling the drag boundary vs restoring previous floating geometry.
    Maximize,
    /// Hide/close the window and emit [`SubWindowClosed`].
    Close,
}

/// Message emitted when a user clicks the Close button on a [`super::window::SubWindow`].
#[derive(Message, Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubWindowClosed {
    /// Closed window entity.
    pub window: Entity,
}

/// Marker attached to a titlebar action button (close, minimize, maximize).
#[derive(Component, Debug, Clone, Copy)]
pub struct SubWindowControlButton {
    /// Owning window entity.
    pub window: Entity,
    /// Action performed on click/activate.
    pub action: SubWindowAction,
}

/// Directional edge or corner for interactive [`super::window::SubWindow`] resizing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubWindowResizeEdge {
    /// Right border.
    East,
    /// Left border.
    West,
    /// Bottom border.
    South,
    /// Top border.
    North,
    /// Bottom-right corner.
    SouthEast,
    /// Bottom-left corner.
    SouthWest,
    /// Top-right corner.
    NorthEast,
    /// Top-left corner.
    NorthWest,
}

/// Marker attached to invisible edge/corner resize handles of floating windows.
#[derive(Component, Debug, Clone, Copy)]
pub struct SubWindowResizeHandle {
    /// Owning window entity.
    pub window: Entity,
    /// Edge/corner being dragged.
    pub edge: SubWindowResizeEdge,
}

/// Marker highlighting a [`DockAreaState`] while a dragged window hovers over its drop zone.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct DockDropZoneHighlight {
    /// `true` when an actively dragged window is hovering over this dock zone.
    pub active: bool,
}

/// Spawns interactive Minimize, Maximize, and Close buttons inside a window titlebar using
/// crisp monochrome vector SDF icons & geometric outlines.
pub fn spawn_window_control_buttons(header: &mut ChildSpawnerCommands<'_>, window_entity: Entity) {
    let controls = [
        (SubWindowAction::Minimize, "Minimize window"),
        (SubWindowAction::Maximize, "Maximize or restore window"),
        (SubWindowAction::Close, "Close window"),
    ];
    header
        .spawn(Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(4.0),
            ..default()
        })
        .with_children(|row| {
            for (action, label) in controls {
                row.spawn((
                    Button,
                    Node {
                        width: Val::Px(22.0),
                        height: Val::Px(22.0),
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    TouchTargetMinimum {
                        pointer_min: Vec2::new(22.0, 22.0),
                        touch_min: Vec2::splat(MIN_TOUCH_TARGET_PX),
                    },
                    Interaction::None,
                    ThemedStyle {
                        surface: Some(SurfaceRole::Transparent),
                        radius: Some(RadiusRole::Full),
                        interactive_state_layer: true,
                        force_borderless: true,
                        ..default()
                    },
                    SubWindowControlButton {
                        window: window_entity,
                        action,
                    },
                    A11yNode::new(A11yRole::Button).label(label),
                    next_auto_tab_index(),
                ))
                .with_children(|btn| match action {
                    SubWindowAction::Minimize => {
                        btn.spawn((
                            Node {
                                width: Val::Px(11.0),
                                height: Val::Px(11.0),
                                ..default()
                            },
                            crate::surfaces::VutIconSurface {
                                glyph: Some(vut_core::IconGlyph::Minus),
                                ink: InkRole::OnSurfaceMuted,
                                color_override: None,
                                stroke: 0.14,
                                mirror_in_rtl: false,
                                opacity: 0.9,
                            },
                            Pickable::IGNORE,
                        ));
                    }
                    SubWindowAction::Maximize => {
                        btn.spawn((
                            Node {
                                width: Val::Px(9.0),
                                height: Val::Px(9.0),
                                border: UiRect::all(Val::Px(1.5)),
                                border_radius: BorderRadius::all(Val::Px(2.0)),
                                ..default()
                            },
                            ThemedStyle {
                                surface: Some(SurfaceRole::Transparent),
                                border: Some(BorderRole::Outline),
                                ..default()
                            },
                            Pickable::IGNORE,
                        ));
                    }
                    SubWindowAction::Close => {
                        btn.spawn((
                            Node {
                                width: Val::Px(11.0),
                                height: Val::Px(11.0),
                                ..default()
                            },
                            crate::surfaces::VutIconSurface {
                                glyph: Some(vut_core::IconGlyph::Close),
                                ink: InkRole::OnSurfaceMuted,
                                color_override: None,
                                stroke: 0.14,
                                mirror_in_rtl: false,
                                opacity: 0.9,
                            },
                            Pickable::IGNORE,
                        ));
                    }
                })
                .observe(on_window_control_click)
                .observe(on_window_control_activate);
            }
        });
}

fn edge_handle_node(edge: SubWindowResizeEdge) -> Node {
    let mut n = Node {
        position_type: PositionType::Absolute,
        ..default()
    };
    match edge {
        SubWindowResizeEdge::East => {
            n.right = Val::Px(0.0);
            n.top = Val::Px(RESIZE_CORNER_SIZE_PX);
            n.bottom = Val::Px(RESIZE_CORNER_SIZE_PX);
            n.width = Val::Px(RESIZE_HANDLE_THICKNESS_PX);
        }
        SubWindowResizeEdge::West => {
            n.left = Val::Px(0.0);
            n.top = Val::Px(RESIZE_CORNER_SIZE_PX);
            n.bottom = Val::Px(RESIZE_CORNER_SIZE_PX);
            n.width = Val::Px(RESIZE_HANDLE_THICKNESS_PX);
        }
        SubWindowResizeEdge::South => {
            n.bottom = Val::Px(0.0);
            n.left = Val::Px(RESIZE_CORNER_SIZE_PX);
            n.right = Val::Px(RESIZE_CORNER_SIZE_PX);
            n.height = Val::Px(RESIZE_HANDLE_THICKNESS_PX);
        }
        SubWindowResizeEdge::North => {
            n.top = Val::Px(0.0);
            n.left = Val::Px(RESIZE_CORNER_SIZE_PX);
            n.right = Val::Px(RESIZE_CORNER_SIZE_PX);
            n.height = Val::Px(RESIZE_HANDLE_THICKNESS_PX);
        }
        SubWindowResizeEdge::SouthEast => {
            n.right = Val::Px(0.0);
            n.bottom = Val::Px(0.0);
            n.width = Val::Px(RESIZE_CORNER_SIZE_PX);
            n.height = Val::Px(RESIZE_CORNER_SIZE_PX);
        }
        SubWindowResizeEdge::SouthWest => {
            n.left = Val::Px(0.0);
            n.bottom = Val::Px(0.0);
            n.width = Val::Px(RESIZE_CORNER_SIZE_PX);
            n.height = Val::Px(RESIZE_CORNER_SIZE_PX);
        }
        SubWindowResizeEdge::NorthEast => {
            n.right = Val::Px(0.0);
            n.top = Val::Px(0.0);
            n.width = Val::Px(RESIZE_CORNER_SIZE_PX);
            n.height = Val::Px(RESIZE_CORNER_SIZE_PX);
        }
        SubWindowResizeEdge::NorthWest => {
            n.left = Val::Px(0.0);
            n.top = Val::Px(0.0);
            n.width = Val::Px(RESIZE_CORNER_SIZE_PX);
            n.height = Val::Px(RESIZE_CORNER_SIZE_PX);
        }
    }
    n
}

const fn edge_cursor_icon(edge: SubWindowResizeEdge) -> bevy::window::SystemCursorIcon {
    match edge {
        SubWindowResizeEdge::East | SubWindowResizeEdge::West => {
            bevy::window::SystemCursorIcon::EwResize
        }
        SubWindowResizeEdge::North | SubWindowResizeEdge::South => {
            bevy::window::SystemCursorIcon::NsResize
        }
        SubWindowResizeEdge::NorthWest | SubWindowResizeEdge::SouthEast => {
            bevy::window::SystemCursorIcon::NwseResize
        }
        SubWindowResizeEdge::NorthEast | SubWindowResizeEdge::SouthWest => {
            bevy::window::SystemCursorIcon::NeswResize
        }
    }
}

/// Spawns 8 interactive edge & corner resize handles on a floating [`super::window::SubWindow`].
pub fn spawn_window_resize_handles(win: &mut ChildSpawnerCommands<'_>, window_entity: Entity) {
    const EDGES: [SubWindowResizeEdge; 8] = [
        SubWindowResizeEdge::East,
        SubWindowResizeEdge::West,
        SubWindowResizeEdge::South,
        SubWindowResizeEdge::North,
        SubWindowResizeEdge::SouthEast,
        SubWindowResizeEdge::SouthWest,
        SubWindowResizeEdge::NorthEast,
        SubWindowResizeEdge::NorthWest,
    ];
    for edge in EDGES {
        win.spawn((
            edge_handle_node(edge),
            Interaction::None,
            bevy::window::CursorIcon::System(edge_cursor_icon(edge)),
            SubWindowResizeHandle {
                window: window_entity,
                edge,
            },
            ZIndex(5),
        ))
        .observe(on_window_resize_drag_start)
        .observe(on_window_resize_drag)
        .observe(on_window_resize_drag_end);
    }
}

/// Raises a floating window to the top of the Z-order on pointer press (skipping docked/closed).
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn raise_window_on_press(
    trigger: On<'_, '_, PointerPress>,
    windows: Query<'_, '_, (&Node, &SubWindowState)>,
    mut z_mgr: Option<ResMut<'_, WindowZOrderManager>>,
    mut commands: Commands<'_, '_>,
) {
    if let Ok((node, state)) = windows.get(trigger.entity) {
        if node.position_type != PositionType::Absolute
            || state.display_mode == SubWindowDisplayMode::Closed
        {
            return;
        }
        if let Some(ref mut mgr) = z_mgr
            && let Some(next) = mgr.raise(trigger.entity)
        {
            commands.entity(trigger.entity).insert(next);
        }
    }
}

type WindowActionQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        &'static mut SubWindowState,
        Option<&'static Children>,
        Option<&'static crate::bounds::CachedLogicalBounds>,
    ),
>;

type WindowChildChromeQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        Has<SubWindowBody>,
        Has<SubWindowResizeHandle>,
    ),
    Without<SubWindowState>,
>;

fn snapshot_floating_rect(
    node: &Node,
    cached: Option<&crate::bounds::CachedLogicalBounds>,
    min_size: Vec2,
) -> (f32, f32, f32, f32) {
    let l = match node.left {
        Val::Px(v) => v,
        _ => cached.filter(|b| b.valid).map_or(0.0, |b| b.min.x),
    };
    let t = match node.top {
        Val::Px(v) => v,
        _ => cached.filter(|b| b.valid).map_or(0.0, |b| b.min.y),
    };
    let w = match node.width {
        Val::Px(v) => v.max(min_size.x),
        _ => cached
            .filter(|b| b.valid && b.size.x > 1.0)
            .map_or_else(|| 320.0_f32.max(min_size.x), |b| b.size.x.max(min_size.x)),
    };
    let h = match node.height {
        Val::Px(v) => v.max(min_size.y),
        _ => cached
            .filter(|b| b.valid && b.size.y > 1.0)
            .map_or_else(|| 240.0_f32.max(min_size.y), |b| b.size.y.max(min_size.y)),
    };
    (l, t, w, h)
}

fn set_window_children_visibility(
    children_opt: Option<&Children>,
    chrome_children: &mut WindowChildChromeQuery<'_, '_>,
    show_body: bool,
    show_resize: bool,
) {
    let Some(children) = children_opt else {
        return;
    };
    let body_disp = if show_body {
        Display::Flex
    } else {
        Display::None
    };
    let handle_disp = if show_resize {
        Display::Flex
    } else {
        Display::None
    };
    for child in children.iter() {
        if let Ok((mut c_node, is_body, is_handle)) = chrome_children.get_mut(child) {
            if is_body && c_node.display != body_disp {
                c_node.display = body_disp;
            }
            if is_handle && c_node.display != handle_disp {
                c_node.display = handle_disp;
            }
        }
    }
}

fn apply_window_action(
    control: SubWindowControlButton,
    windows: &mut WindowActionQuery<'_, '_>,
    chrome_children: &mut WindowChildChromeQuery<'_, '_>,
    closed_out: &mut MessageWriter<'_, SubWindowClosed>,
    commands: &mut Commands<'_, '_>,
) {
    let Ok((mut node, mut state, children_opt, cached)) = windows.get_mut(control.window) else {
        return;
    };
    match control.action {
        SubWindowAction::Close => {
            node.display = Display::None;
            state.display_mode = SubWindowDisplayMode::Closed;
            state.is_dragging = false;
            closed_out.write(SubWindowClosed {
                window: control.window,
            });
        }
        SubWindowAction::Minimize => {
            if state.display_mode == SubWindowDisplayMode::Minimized {
                state.display_mode = SubWindowDisplayMode::Normal;
                set_window_children_visibility(
                    children_opt,
                    chrome_children,
                    true,
                    state.resizable,
                );
                if let Some((l, t, w, h)) = state.saved_rect.take() {
                    if node.position_type == PositionType::Absolute {
                        node.left = Val::Px(l);
                        node.top = Val::Px(t);
                        node.width = Val::Px(w);
                    }
                    node.height = Val::Px(h);
                }
            } else {
                if state.display_mode == SubWindowDisplayMode::Normal {
                    state.saved_rect = Some(snapshot_floating_rect(&node, cached, state.min_size));
                } else if state.display_mode == SubWindowDisplayMode::Maximized
                    && let Some((l, t, w, _)) = state.saved_rect
                {
                    node.left = Val::Px(l);
                    node.top = Val::Px(t);
                    node.width = Val::Px(w);
                }
                state.display_mode = SubWindowDisplayMode::Minimized;
                set_window_children_visibility(children_opt, chrome_children, false, false);
                node.height = Val::Auto;
            }
        }
        SubWindowAction::Maximize => {
            if state.display_mode == SubWindowDisplayMode::Maximized {
                state.display_mode = SubWindowDisplayMode::Normal;
                set_window_children_visibility(
                    children_opt,
                    chrome_children,
                    true,
                    state.resizable,
                );
                if let Some((l, t, w, h)) = state.saved_rect.take() {
                    node.left = Val::Px(l);
                    node.top = Val::Px(t);
                    node.width = Val::Px(w);
                    node.height = Val::Px(h);
                }
            } else {
                if state.display_mode == SubWindowDisplayMode::Normal || state.saved_rect.is_none()
                {
                    state.saved_rect = Some(snapshot_floating_rect(&node, cached, state.min_size));
                }
                state.display_mode = SubWindowDisplayMode::Maximized;
                set_window_children_visibility(children_opt, chrome_children, true, false);
                node.position_type = PositionType::Absolute;
                node.left = Val::Px(0.0);
                node.top = Val::Px(0.0);
                node.width = Val::Percent(100.0);
                node.height = Val::Percent(100.0);
                commands
                    .entity(control.window)
                    .set_parent_in_place(state.drag_boundary);
            }
        }
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_window_control_click(
    trigger: On<'_, '_, PointerClick>,
    arena: Option<Res<'_, crate::touch::TouchGestureArena>>,
    controls: Query<'_, '_, &SubWindowControlButton>,
    mut windows: WindowActionQuery<'_, '_>,
    mut chrome_children: WindowChildChromeQuery<'_, '_>,
    mut closed_out: MessageWriter<'_, SubWindowClosed>,
    mut commands: Commands<'_, '_>,
) {
    if crate::touch::should_suppress_touch_click(
        trigger.pointer.id,
        trigger.entity,
        arena.as_deref(),
    ) {
        return;
    }
    if let Ok(&ctrl) = controls.get(trigger.entity) {
        apply_window_action(
            ctrl,
            &mut windows,
            &mut chrome_children,
            &mut closed_out,
            &mut commands,
        );
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_window_control_activate(
    trigger: On<'_, '_, FocusActivate>,
    controls: Query<'_, '_, &SubWindowControlButton>,
    mut windows: WindowActionQuery<'_, '_>,
    mut chrome_children: WindowChildChromeQuery<'_, '_>,
    mut closed_out: MessageWriter<'_, SubWindowClosed>,
    mut commands: Commands<'_, '_>,
) {
    if let Ok(&ctrl) = controls.get(trigger.target) {
        apply_window_action(
            ctrl,
            &mut windows,
            &mut chrome_children,
            &mut closed_out,
            &mut commands,
        );
    }
}

/// Applies directional edge/corner resize deltas clamped by `SubWindowState::min_size` and top edge.
pub fn apply_window_resize_delta(
    node: &mut Node,
    computed_logical_size: Vec2,
    min_size: Vec2,
    edge: SubWindowResizeEdge,
    delta: Vec2,
) {
    if !delta.is_finite() {
        return;
    }
    let mut left = if let Val::Px(v) = node.left { v } else { 0.0 };
    let mut top = if let Val::Px(v) = node.top { v } else { 0.0 };
    let mut width = if let Val::Px(v) = node.width {
        v
    } else {
        computed_logical_size.x.max(min_size.x)
    };
    let mut height = if let Val::Px(v) = node.height {
        v
    } else {
        computed_logical_size.y.max(min_size.y)
    };

    let east = matches!(
        edge,
        SubWindowResizeEdge::East | SubWindowResizeEdge::NorthEast | SubWindowResizeEdge::SouthEast
    );
    let west = matches!(
        edge,
        SubWindowResizeEdge::West | SubWindowResizeEdge::NorthWest | SubWindowResizeEdge::SouthWest
    );
    let south = matches!(
        edge,
        SubWindowResizeEdge::South
            | SubWindowResizeEdge::SouthEast
            | SubWindowResizeEdge::SouthWest
    );
    let north = matches!(
        edge,
        SubWindowResizeEdge::North
            | SubWindowResizeEdge::NorthEast
            | SubWindowResizeEdge::NorthWest
    );

    if east {
        width = (width + delta.x).max(min_size.x);
    }
    if west {
        let next_w = (width - delta.x).max(min_size.x);
        left += width - next_w;
        width = next_w;
    }
    if south {
        height = (height + delta.y).max(min_size.y);
    }
    if north {
        // Prevent dragging the north border above `top = 0.0` so the titlebar stays visible.
        let clamped_dy = delta.y.max(-top.max(0.0));
        let next_h = (height - clamped_dy).max(min_size.y);
        top = (top + (height - next_h)).max(0.0);
        height = next_h;
    }

    node.left = Val::Px(left);
    node.top = Val::Px(top);
    node.width = Val::Px(width);
    node.height = Val::Px(height);
}

fn on_window_resize_drag_start(
    mut trigger: On<'_, '_, PointerDragStart>,
    mut arena: Option<ResMut<'_, crate::touch::TouchGestureArena>>,
) {
    if !crate::touch::claim_touch_drag(trigger.pointer.id, trigger.entity, arena.as_deref_mut()) {
        return;
    }
    trigger.propagate(false);
}

fn on_window_resize_drag(
    mut trigger: On<'_, '_, PointerDrag>,
    ui_scale: Option<Res<'_, UiScale>>,
    mut arena: Option<ResMut<'_, crate::touch::TouchGestureArena>>,
    handles: Query<'_, '_, &SubWindowResizeHandle>,
    mut windows: Query<'_, '_, (&mut Node, &ComputedNode, &SubWindowState)>,
) {
    if !crate::touch::claim_touch_drag(trigger.pointer.id, trigger.entity, arena.as_deref_mut()) {
        return;
    }
    trigger.propagate(false);
    let Ok(handle) = handles.get(trigger.entity) else {
        return;
    };
    let Ok((mut node, computed, state)) = windows.get_mut(handle.window) else {
        return;
    };
    if !state.resizable
        || node.position_type != PositionType::Absolute
        || state.display_mode != SubWindowDisplayMode::Normal
    {
        return;
    }
    let scale = ui_scale.map_or(1.0, |s| {
        if s.0.is_finite() && s.0 > 0.01 {
            s.0
        } else {
            1.0
        }
    });
    let inv = computed.inverse_scale_factor();
    let logical_size = if inv.is_finite() && inv > 0.0 {
        computed.size() * inv
    } else {
        computed.size()
    };
    apply_window_resize_delta(
        &mut node,
        logical_size,
        state.min_size,
        handle.edge,
        trigger.event().delta / scale,
    );
}

fn on_window_resize_drag_end(
    trigger: On<'_, '_, PointerDragEnd>,
    mut arena: Option<ResMut<'_, crate::touch::TouchGestureArena>>,
) {
    if let Some(a) = arena.as_deref_mut() {
        a.release_owner(trigger.entity);
    }
}

type DraggingWindowQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static SubWindowState,
        Option<&'static crate::bounds::CachedLogicalBounds>,
        Option<&'static GlobalTransform>,
        Option<&'static UiGlobalTransform>,
        Option<&'static ComputedNode>,
    ),
>;

type DockDropZoneQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static crate::bounds::CachedLogicalBounds>,
        Option<&'static GlobalTransform>,
        Option<&'static UiGlobalTransform>,
        &'static ComputedNode,
        &'static mut DockDropZoneHighlight,
        Option<&'static mut ThemedStyle>,
    ),
    With<DockAreaState>,
>;

/// Highlights hovered [`DockAreaState`] drop zones while any [`SubWindowState`] is being dragged.
///
/// Uses pre-calculated `HiDPI`-normalized [`crate::bounds::CachedLogicalBounds`], early-outs in
/// `O(1)` when no window is dragging and no drop zone is highlighted, and always resets inactive
/// dock zones cleanly to `BorderRole::None` + `SurfaceRole::Transparent` so no stale wireframe
/// borders ever remain after dragging ends.
pub fn sync_dock_drop_zone_highlights(
    dragging_windows: DraggingWindowQuery<'_, '_>,
    mut docks: DockDropZoneQuery<'_, '_>,
    mut any_highlighted: Local<'_, bool>,
) {
    let dragged_center = dragging_windows
        .iter()
        .find(|(st, _, _, _, _)| st.is_dragging)
        .and_then(|(_, cached, gt, ui_gt, comp)| {
            if let Some(b) = cached
                && b.valid
            {
                return Some(b.center);
            }
            if let Some(c) = comp {
                let b = crate::bounds::CachedLogicalBounds::from_layout(c, ui_gt, gt);
                if b.valid {
                    return Some(b.center);
                }
            }
            gt.map(|g| g.translation().truncate())
        });

    if dragged_center.is_none() && !*any_highlighted {
        return;
    }

    let mut still_active = false;
    for (cached, dock_gt, dock_ui_gt, dock_comp, mut hl, style_opt) in &mut docks {
        let active = dragged_center.is_some_and(|wc| {
            if let Some(b) = cached
                && b.valid
            {
                return b.contains_point(wc);
            }
            let b = crate::bounds::CachedLogicalBounds::from_layout(dock_comp, dock_ui_gt, dock_gt);
            b.contains_point(wc)
        });
        if active {
            still_active = true;
        }
        if hl.active != active {
            hl.active = active;
            if let Some(mut style) = style_opt {
                if active {
                    style.border = Some(BorderRole::Primary);
                    style.surface = Some(SurfaceRole::PrimarySoft);
                    style.radius = Some(RadiusRole::Lg);
                } else {
                    style.border = Some(BorderRole::None);
                    style.surface = Some(SurfaceRole::Transparent);
                }
            }
        }
    }
    *any_highlighted = still_active;
}

/// Allows keyboard-focused window headers (`Arrows` move, `Shift+Arrows` resize) and
/// `SplitDivider`s (`Arrows` resize) to operate completely keyboard-first.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_subwindow_keyboard_move_and_resize(
    mut key_events: MessageReader<'_, '_, KeyboardInput>,
    keys: Option<Res<'_, ButtonInput<KeyCode>>>,
    focus_mgr: Option<Res<'_, FocusManager>>,
    headers: Query<'_, '_, &SubWindowHeader>,
    bounds_q: Query<'_, '_, &crate::bounds::CachedLogicalBounds>,
    mut windows: Query<'_, '_, (&mut Node, &ComputedNode, &SubWindowState)>,
) {
    let Some(focused) = focus_mgr.and_then(|fm| fm.focused_entity) else {
        key_events.clear();
        return;
    };
    let Ok(header) = headers.get(focused) else {
        // Always drain cursor so stale arrow presses never replay when focus enters a header later.
        key_events.clear();
        return;
    };
    let shift = keys
        .as_deref()
        .is_some_and(|k| k.pressed(KeyCode::ShiftLeft) || k.pressed(KeyCode::ShiftRight));

    for ev in key_events.read() {
        if ev.state != ButtonState::Pressed {
            continue;
        }
        let delta = match ev.key_code {
            KeyCode::ArrowLeft => Vec2::new(-KEYBOARD_MOVE_STEP_PX, 0.0),
            KeyCode::ArrowRight => Vec2::new(KEYBOARD_MOVE_STEP_PX, 0.0),
            KeyCode::ArrowUp => Vec2::new(0.0, -KEYBOARD_MOVE_STEP_PX),
            KeyCode::ArrowDown => Vec2::new(0.0, KEYBOARD_MOVE_STEP_PX),
            _ => continue,
        };
        if let Ok((mut node, comp, state)) = windows.get_mut(header.parent_window)
            && node.position_type == PositionType::Absolute
            && state.display_mode != SubWindowDisplayMode::Closed
        {
            let inv = comp.inverse_scale_factor();
            let win_logical = if inv.is_finite() && inv > 0.0 {
                comp.size() * inv
            } else {
                comp.size()
            };
            if shift && state.resizable && state.display_mode == SubWindowDisplayMode::Normal {
                apply_window_resize_delta(
                    &mut node,
                    win_logical,
                    state.min_size,
                    SubWindowResizeEdge::SouthEast,
                    delta,
                );
            } else if state.display_mode != SubWindowDisplayMode::Maximized {
                let cur_l = if let Val::Px(l) = node.left { l } else { 0.0 };
                let cur_t = if let Val::Px(t) = node.top { t } else { 0.0 };
                let bound_size = match bounds_q.get(state.drag_boundary) {
                    Ok(b) if b.valid => b.size,
                    Ok(_) => Vec2::ZERO,
                    Err(err) => {
                        tracing::trace!(
                            boundary = ?state.drag_boundary,
                            "SubWindow drag boundary lacks CachedLogicalBounds during move: {err}"
                        );
                        Vec2::ZERO
                    }
                };
                let clamped = super::window::clamp_window_position(
                    Vec2::new(cur_l + delta.x, cur_t + delta.y),
                    win_logical,
                    bound_size,
                );
                node.left = Val::Px(clamped.x);
                node.top = Val::Px(clamped.y);
            }
        }
    }
}

/// Keyboard `Arrow` resizing for focused [`super::split_pane::SplitDivider`]s.
pub fn handle_split_divider_keyboard_resize(
    mut key_events: MessageReader<'_, '_, KeyboardInput>,
    focus_mgr: Option<Res<'_, FocusManager>>,
    mut ctx: super::split_pane::SplitResizeCtx<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    let Some(focused) = focus_mgr
        .and_then(|fm| fm.focused_entity)
        .filter(|&e| ctx.is_divider(e))
    else {
        key_events.clear();
        return;
    };
    for ev in key_events.read() {
        if ev.state != ButtonState::Pressed {
            continue;
        }
        let delta = match ev.key_code {
            KeyCode::ArrowLeft => Vec2::new(-KEYBOARD_MOVE_STEP_PX, 0.0),
            KeyCode::ArrowRight => Vec2::new(KEYBOARD_MOVE_STEP_PX, 0.0),
            KeyCode::ArrowUp => Vec2::new(0.0, -KEYBOARD_MOVE_STEP_PX),
            KeyCode::ArrowDown => Vec2::new(0.0, KEYBOARD_MOVE_STEP_PX),
            _ => continue,
        };
        super::split_pane::resize_adjacent_panes(focused, delta, 1.0, &mut ctx, &mut commands);
    }
}

/// Re-clamps floating and maximized [`SubWindowState`] nodes strictly when their drag boundary
/// shrinks or resizes (`0.0 ns` and zero ECS mutations on steady frames).
pub fn reclamp_subwindows_on_boundary_resize(
    changed_bounds: Query<
        '_,
        '_,
        (Entity, &crate::bounds::CachedLogicalBounds),
        Changed<crate::bounds::CachedLogicalBounds>,
    >,
    mut windows: Query<'_, '_, (&mut Node, &ComputedNode, &SubWindowState)>,
) {
    if changed_bounds.is_empty() {
        return;
    }
    for (mut node, comp, state) in &mut windows {
        if node.as_ref().position_type != PositionType::Absolute
            || state.display_mode == SubWindowDisplayMode::Closed
            || state.is_dragging
        {
            continue;
        }
        let Ok((_, b)) = changed_bounds.get(state.drag_boundary) else {
            continue;
        };
        if !b.valid || b.size.x < 32.0 || b.size.y < 32.0 {
            continue;
        }
        if state.display_mode == SubWindowDisplayMode::Maximized {
            let want_w = Val::Px(b.size.x);
            let want_h = Val::Px(b.size.y);
            if node.as_ref().width != want_w || node.as_ref().height != want_h {
                node.width = want_w;
                node.height = want_h;
            }
            continue;
        }
        let inv = {
            let v = comp.inverse_scale_factor();
            if v.is_finite() && v > f32::EPSILON {
                v
            } else {
                1.0
            }
        };
        let mut win_sz = comp.size() * inv;
        // Shrink oversized floating windows when the host window/fold narrows below their width.
        if state.resizable && state.display_mode == SubWindowDisplayMode::Normal {
            if let Val::Px(cur_w) = node.as_ref().width {
                let max_w = (b.size.x - 16.0).max(state.min_size.x.min(b.size.x));
                if cur_w > max_w + 0.5 {
                    node.width = Val::Px(max_w);
                    win_sz.x = max_w;
                }
            }
            if let Val::Px(cur_h) = node.as_ref().height {
                let max_h = (b.size.y - 16.0).max(state.min_size.y.min(b.size.y));
                if cur_h > max_h + 0.5 {
                    node.height = Val::Px(max_h);
                    win_sz.y = max_h;
                }
            }
        }
        let Val::Px(cur_l) = node.as_ref().left else {
            continue;
        };
        let Val::Px(cur_t) = node.as_ref().top else {
            continue;
        };
        let clamped = Vec2::new(
            cur_l.clamp(0.0, (b.size.x - win_sz.x).max(0.0)),
            cur_t.clamp(0.0, (b.size.y - win_sz.y).max(0.0)),
        );
        if (clamped.x - cur_l).abs() > 0.5 || (clamped.y - cur_t).abs() > 0.5 {
            node.left = Val::Px(clamped.x);
            node.top = Val::Px(clamped.y);
        }
    }
}

/// Plugin registering window Z-order management, close events, drop-zone highlights, and keyboard movement.
#[derive(Debug, Default, Clone, Copy)]
pub struct VutDockingPlugin;

impl Plugin for VutDockingPlugin {
    fn build(&self, app: &mut App) {
        use bevy::ecs::schedule::common_conditions::any_with_component;
        app.init_resource::<WindowZOrderManager>()
            .add_message::<SubWindowClosed>()
            .add_message::<KeyboardInput>()
            .add_systems(
                Update,
                (
                    sync_dock_drop_zone_highlights.run_if(any_with_component::<DockAreaState>),
                    reclamp_subwindows_on_boundary_resize
                        .run_if(any_with_component::<SubWindowState>),
                    handle_subwindow_keyboard_move_and_resize,
                    handle_split_divider_keyboard_resize,
                    super::spatial::update_window_spatial_3d
                        .run_if(any_with_component::<super::spatial::WindowSpatial3d>),
                ),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_drop_zone_highlight_clears_border_cleanly_after_drag_ends() {
        let mut app = App::new();
        app.add_systems(Update, sync_dock_drop_zone_highlights);

        let dock = app
            .world_mut()
            .spawn((
                DockAreaState,
                DockDropZoneHighlight::default(),
                ThemedStyle {
                    surface: Some(SurfaceRole::Transparent),
                    border: Some(BorderRole::None),
                    ..default()
                },
                ComputedNode {
                    size: Vec2::new(300.0, 400.0),
                    inverse_scale_factor: 1.0,
                    ..default()
                },
                crate::bounds::CachedLogicalBounds {
                    min: Vec2::new(0.0, 0.0),
                    max: Vec2::new(300.0, 400.0),
                    center: Vec2::new(150.0, 200.0),
                    size: Vec2::new(300.0, 400.0),
                    inverse_scale_factor: 1.0,
                    valid: true,
                },
            ))
            .id();

        let win = app
            .world_mut()
            .spawn((
                SubWindowState {
                    drag_boundary: Entity::PLACEHOLDER,
                    is_dragging: true,
                    display_mode: SubWindowDisplayMode::Normal,
                    saved_rect: None,
                    min_size: Vec2::new(160.0, 120.0),
                    resizable: true,
                },
                crate::bounds::CachedLogicalBounds {
                    min: Vec2::new(80.0, 120.0),
                    max: Vec2::new(220.0, 260.0),
                    center: Vec2::new(150.0, 190.0),
                    size: Vec2::new(140.0, 140.0),
                    inverse_scale_factor: 1.0,
                    valid: true,
                },
            ))
            .id();

        app.update();
        let style_active = app.world().get::<ThemedStyle>(dock);
        assert_eq!(
            style_active.and_then(|s| s.border),
            Some(BorderRole::Primary)
        );
        assert_eq!(
            style_active.and_then(|s| s.surface),
            Some(SurfaceRole::PrimarySoft)
        );

        // End drag -> border MUST become Some(BorderRole::None), never None (which leaves stale border).
        if let Some(mut st) = app.world_mut().get_mut::<SubWindowState>(win) {
            st.is_dragging = false;
        }
        app.update();
        let style_cleared = app.world().get::<ThemedStyle>(dock);
        assert_eq!(style_cleared.and_then(|s| s.border), Some(BorderRole::None));
        assert_eq!(
            style_cleared.and_then(|s| s.surface),
            Some(SurfaceRole::Transparent)
        );
    }
}
