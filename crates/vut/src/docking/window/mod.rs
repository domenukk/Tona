use bevy::{ecs::hierarchy::ChildSpawnerCommands, prelude::*, ui::ComputedNode};

use super::manager::DockAreaState;
use crate::{
    Interaction,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    theme::{TactilePalette, ThemeTokens, ThemedColor},
    widget::{Widget, WidgetTuple},
};

/// Lifecycle display state of a [`SubWindow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubWindowDisplayMode {
    /// Standard visible window.
    #[default]
    Normal,
    /// Collapsed to titlebar only.
    Minimized,
    /// Expanded to fill its drag boundary.
    Maximized,
    /// Hidden / closed.
    Closed,
}

/// Marker for the collapsible content body inside a [`SubWindow`].
#[derive(Component, Debug)]
pub struct SubWindowBody;

/// Sub window state component.
#[derive(Component, Debug)]
#[require(crate::bounds::CachedLogicalBounds)]
pub struct SubWindowState {
    /// Drag boundary.
    pub drag_boundary: Entity,
    /// Is dragging.
    pub is_dragging: bool,
    /// Current window display mode (`Normal`, `Minimized`, `Maximized`, or `Closed`).
    pub display_mode: SubWindowDisplayMode,
    /// Saved floating rectangle `(left, top, width, height)` for restore after maximize/minimize.
    pub saved_rect: Option<(f32, f32, f32, f32)>,
    /// Minimum floating window dimensions `(min_w, min_h)`.
    pub min_size: Vec2,
    /// Whether edge/corner resize handles are active on this window.
    pub resizable: bool,
}

/// Sub window header component.
#[derive(Component, Debug)]
pub struct SubWindowHeader {
    /// Parent window.
    pub parent_window: Entity,
}

/// Visual chrome configuration for a [`SubWindow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubWindowChrome {
    /// Enable modern translucent frosted glass chrome & tactile titlebar.
    pub frosted: bool,
    /// When `true`, uses crisp square `0 px` corners suitable for edge-to-edge docked panes.
    pub docked: bool,
    /// Whether floating resize handles are spawned (`true` by default).
    pub resizable: bool,
}

impl Default for SubWindowChrome {
    fn default() -> Self {
        Self {
            frosted: false,
            docked: false,
            resizable: true,
        }
    }
}

/// Sub window component (draggable floating/dockable window with optional frosted glass chrome).
#[derive(Debug)]
pub struct SubWindow<C: WidgetTuple = ()> {
    /// Title.
    pub title: String,
    /// Drag boundary.
    pub drag_boundary: Entity,
    /// State key.
    pub state_key: Option<String>,
    /// Chrome & docking flags.
    pub chrome: SubWindowChrome,
    /// Whether interactive minimize/maximize/close chrome buttons are shown (`true` by default).
    pub show_controls: bool,
    /// Minimum window dimensions when resizing (`200x120` default).
    pub min_size: Vec2,
    /// Modifier.
    pub modifier: Modifier,
    /// Children.
    pub children: C,
}

impl SubWindow<()> {
    /// Creates a new instance.
    pub fn new(title: impl Into<String>, drag_boundary: Entity) -> Self {
        Self {
            title: title.into(),
            drag_boundary,
            state_key: None,
            chrome: SubWindowChrome::default(),
            show_controls: true,
            min_size: Vec2::new(200.0, 120.0),
            modifier: Modifier::new()
                .column()
                .size(Val::Percent(100.0), Val::Percent(100.0))
                .flex_grow(1.0)
                .border(UiRect::all(Val::Px(2.0)))
                .border_theme(TactilePalette::InsetGrey),
            children: (),
        }
    }
}

impl<C: WidgetTuple> SubWindow<C> {
    /// Children.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> SubWindow<C2> {
        SubWindow {
            title: self.title,
            drag_boundary: self.drag_boundary,
            state_key: self.state_key,
            chrome: self.chrome,
            show_controls: self.show_controls,
            min_size: self.min_size,
            modifier: self.modifier,
            children,
        }
    }

    /// State key.
    #[must_use]
    pub fn state_key(mut self, key: impl Into<String>) -> Self {
        self.state_key = Some(key.into());
        self
    }

    /// Enables modern frosted-glass window chrome with a tactile titlebar & subtle drag affordance.
    #[must_use]
    pub fn frosted(mut self, frosted: bool) -> Self {
        self.chrome.frosted = frosted;
        if frosted {
            self.modifier = self.modifier.no_border();
        }
        self
    }

    /// Marks the window docked (`true` = crisp `0 px` square corners; `false` = floating rounded).
    #[must_use]
    pub const fn docked(mut self, docked: bool) -> Self {
        self.chrome.docked = docked;
        self
    }

    /// Enables or disables interactive edge/corner resize handles on floating windows.
    #[must_use]
    pub const fn resizable(mut self, resizable: bool) -> Self {
        self.chrome.resizable = resizable;
        self
    }

    /// Enables or disables interactive minimize/maximize/close titlebar chrome buttons.
    #[must_use]
    pub const fn window_controls(mut self, show_controls: bool) -> Self {
        self.show_controls = show_controls;
        self
    }

    /// Sets the minimum dimensions enforced during interactive window resizing.
    #[must_use]
    pub fn min_size(mut self, min_size: Vec2) -> Self {
        self.min_size = min_size.max(Vec2::splat(80.0));
        self
    }
}

impl<C: WidgetTuple> HasModifier for SubWindow<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

struct HeaderChromeSpec {
    frosted: bool,
    docked: bool,
    contoured: bool,
    show_controls: bool,
    safe_pad: [f32; 4],
}

fn spawn_subwindow_header(
    win: &mut ChildSpawnerCommands<'_>,
    window_entity: Entity,
    title: String,
    spec: HeaderChromeSpec,
) {
    let header_h = if spec.frosted || spec.contoured {
        32.0 + spec.safe_pad[2]
    } else {
        24.0
    };
    let mut header_cmd = win.spawn((
        Node {
            flex_direction: FlexDirection::Row,
            width: Val::Percent(100.0),
            height: Val::Px(header_h),
            padding: UiRect {
                left: Val::Px(12.0 + spec.safe_pad[0]),
                right: Val::Px(12.0 + spec.safe_pad[1]),
                top: Val::Px(4.0 + spec.safe_pad[2]),
                bottom: Val::Px(4.0),
            },
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            column_gap: Val::Px(8.0),
            ..default()
        },
        crate::touch::TouchTargetMinimum {
            pointer_min: Vec2::new(64.0, header_h),
            touch_min: Vec2::new(64.0, vut_core::MIN_TOUCH_TARGET_PX),
        },
        SubWindowHeader {
            parent_window: window_entity,
        },
        crate::focus::next_auto_tab_index(),
        crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Toolbar)
            .label(format!("{title} titlebar")),
        Interaction::None,
        bevy::window::CursorIcon::System(bevy::window::SystemCursorIcon::Grab),
    ));
    if spec.contoured {
        header_cmd.insert(BackgroundColor(Color::NONE));
    } else if spec.frosted {
        header_cmd.insert(crate::theme::ThemedStyle {
            surface: Some(crate::theme::SurfaceRole::ContainerHigh),
            radius: Some(crate::theme::RadiusRole::Lg),
            corner_edges: if spec.docked {
                vut_core::CornerEdges::None
            } else {
                vut_core::CornerEdges::Top
            },
            force_borderless: true,
            ..default()
        });
    } else {
        header_cmd.insert((
            ThemedColor::BackgroundSurfaceDim,
            BackgroundColor(ThemeTokens::default().surface_dim),
        ));
    }
    header_cmd
        .with_children(|header| {
            header
                .spawn(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(8.0),
                    ..default()
                })
                .with_children(|left| {
                    left.spawn((
                        Text::new(title),
                        TextFont {
                            font_size: FontSize::Px(12.0),
                            ..default()
                        },
                        TextLayout::no_wrap(),
                        crate::theme::ThemedStyle::text(
                            vut_core::TextRole::Label,
                            crate::theme::InkRole::OnSurface,
                        ),
                        Pickable::IGNORE,
                    ));
                });
            if spec.show_controls {
                super::controls::spawn_window_control_buttons(header, window_entity);
            }
        })
        .observe(handle_drag_start)
        .observe(handle_drag)
        .observe(handle_drag_end);
}

fn attach_window_persistence_observer(cmd: &mut EntityCommands<'_>, key: String) {
    cmd.insert(crate::persistence::StateKey(key.clone()));
    cmd.observe(
        move |trigger: On<'_, '_, crate::persistence::PushWindowState>,
              mut query: Query<'_, '_, (&mut Node, &SubWindowState)>,
              dock_query: Query<
            '_,
            '_,
            (Entity, &crate::persistence::StateKey),
            With<DockAreaState>,
        >,
              mut commands: Commands<'_, '_>| {
            if trigger.key != key {
                return;
            }
            let state = &trigger.state;
            if let Ok((mut node, sub_window_state)) = query.get_mut(trigger.target) {
                if let Some(dock_key) = &state.dock_target {
                    for (dock_entity, d_key) in dock_query.iter() {
                        if &d_key.0 == dock_key {
                            node.position_type = PositionType::Relative;
                            node.left = Val::Auto;
                            node.top = Val::Auto;
                            node.width = Val::Auto;
                            node.height = Val::Auto;
                            commands
                                .entity(trigger.target)
                                .set_parent_in_place(dock_entity);
                            break;
                        }
                    }
                } else {
                    node.position_type = PositionType::Absolute;
                    if let Some(px) = state.pos_x {
                        node.left = Val::Px(px);
                    }
                    if let Some(py) = state.pos_y {
                        node.top = Val::Px(py);
                    }
                    commands
                        .entity(trigger.target)
                        .set_parent_in_place(sub_window_state.drag_boundary);
                }
            }
        },
    );
}

impl<C: WidgetTuple> Widget for SubWindow<C> {
    fn spawn(mut self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let chrome = self.chrome;
        let has_skin = self.modifier.skin_spec().is_some();
        let eff_contour = self.modifier.effective_contour();
        let contoured = self.modifier.has_non_rect_contour();
        let safe_pad = eff_contour.map_or([0.0; 4], |c| c.safe_content_padding(32.0));
        if contoured {
            self.modifier = self.modifier.no_border();
        }
        let title_label = self.title.clone();
        let mut cmd = parent.spawn((
            Node {
                overflow: if chrome.frosted && !contoured {
                    Overflow::clip()
                } else {
                    Overflow::DEFAULT
                },
                ..default()
            },
            SubWindowState {
                drag_boundary: self.drag_boundary,
                is_dragging: false,
                display_mode: SubWindowDisplayMode::Normal,
                saved_rect: None,
                min_size: self.min_size,
                resizable: chrome.resizable,
            },
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Dialog)
                .label(title_label),
        ));

        self.modifier.apply(&mut cmd);
        if chrome.frosted && !has_skin {
            let corner_edges = if chrome.docked || contoured {
                vut_core::CornerEdges::None
            } else {
                vut_core::CornerEdges::All
            };
            cmd.insert((
                if contoured {
                    crate::theme::ThemedStyle {
                        force_borderless: true,
                        ..default()
                    }
                } else {
                    crate::theme::ThemedStyle {
                        corner_edges,
                        ..crate::theme::ThemedStyle::glass(3)
                    }
                },
                Node {
                    flex_direction: FlexDirection::Column,
                    overflow: if contoured {
                        Overflow::DEFAULT
                    } else {
                        Overflow::clip()
                    },
                    ..default()
                },
            ));
            self.modifier.apply(&mut cmd);
            #[cfg(feature = "glass")]
            {
                let mut glass = crate::surfaces::GlassSurface::frosted(3);
                glass.contour = eff_contour.filter(|c| !matches!(c, vut_core::ShapeContour::Rect));
                if glass.contour.is_some() {
                    cmd.remove::<crate::surfaces::ContourSurface>();
                    cmd.insert(crate::surfaces::ContourHitMask::new(
                        glass.contour.unwrap_or(vut_core::ShapeContour::Rect),
                    ));
                }
                cmd.insert(glass);
            }
        } else if contoured {
            cmd.insert(BackgroundColor(Color::NONE));
        } else {
            cmd.insert((
                ThemedColor::BackgroundSurface,
                BackgroundColor(ThemeTokens::default().surface),
            ));
        }
        cmd.observe(super::controls::raise_window_on_press);
        let window_entity = cmd.id();
        if let Some(key) = self.state_key {
            attach_window_persistence_observer(&mut cmd, key);
        }

        let show_controls = self.show_controls;
        let title = self.title;
        cmd.with_children(|win| {
            spawn_subwindow_header(
                win,
                window_entity,
                title,
                HeaderChromeSpec {
                    frosted: chrome.frosted,
                    docked: chrome.docked,
                    contoured,
                    show_controls,
                    safe_pad,
                },
            );
            win.spawn((
                Node {
                    flex_direction: FlexDirection::Column,
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    padding: if contoured {
                        UiRect {
                            left: Val::Px(safe_pad[0] * 0.5),
                            right: Val::Px(safe_pad[1] * 0.5),
                            top: Val::Px(0.0),
                            bottom: Val::Px(safe_pad[3]),
                        }
                    } else {
                        UiRect::ZERO
                    },
                    ..default()
                },
                SubWindowBody,
            ))
            .with_children(|body| {
                self.children.spawn_all(body, env);
            });
            if chrome.resizable {
                super::controls::spawn_window_resize_handles(win, window_entity);
            }
        });

        window_entity
    }
}

// DRAG OBSERVERS
/// Calculate drag start offset.
#[must_use]
pub fn calculate_drag_start_offset(
    win_center: Vec2,
    win_size: Vec2,
    bound_center: Vec2,
    bound_size: Vec2,
) -> Vec2 {
    let win_left = win_center.x - win_size.x / 2.0;
    let bound_left = bound_center.x - bound_size.x / 2.0;
    let offset_x = win_left - bound_left;

    // +Y is UP in GlobalTransform. So top edge is center.y + size.y/2.
    let win_top = win_center.y + win_size.y / 2.0;
    let bound_top = bound_center.y + bound_size.y / 2.0;
    // In UI, top offset is measured downwards from the boundary's top edge.
    let offset_y = bound_top - win_top;

    Vec2::new(offset_x, offset_y)
}

/// Minimum horizontal grip width (`px`) kept inside the drag boundary so windows never disappear.
pub const MIN_VISIBLE_WINDOW_GRAB_PX: f32 = 56.0;
/// Minimum vertical clearance (`px`) kept below the drag boundary's bottom edge for the titlebar.
pub const MIN_VISIBLE_TITLEBAR_PX: f32 = 32.0;

/// Clamps a floating window's `(left, top)` within `bound_size` so its titlebar stays reachable.
#[must_use]
pub fn clamp_window_position(pos: Vec2, win_size: Vec2, bound_size: Vec2) -> Vec2 {
    if bound_size.x <= 1.0 || bound_size.y <= 1.0 {
        return Vec2::new(pos.x, pos.y.max(0.0));
    }
    let min_x = if win_size.x > MIN_VISIBLE_WINDOW_GRAB_PX {
        MIN_VISIBLE_WINDOW_GRAB_PX - win_size.x
    } else {
        0.0
    };
    let max_x = (bound_size.x - MIN_VISIBLE_WINDOW_GRAB_PX.min(win_size.x.max(1.0))).max(min_x);
    let max_y = (bound_size.y - MIN_VISIBLE_TITLEBAR_PX).max(0.0);
    Vec2::new(pos.x.clamp(min_x, max_x), pos.y.clamp(0.0, max_y))
}

fn resolve_logical_bounds(
    cached: Option<&crate::bounds::CachedLogicalBounds>,
    comp: Option<&ComputedNode>,
    ui_gt: Option<&UiGlobalTransform>,
    gt: Option<&GlobalTransform>,
) -> Option<crate::bounds::CachedLogicalBounds> {
    if let Some(b) = cached
        && b.valid
        && b.size.x > 0.5
        && b.size.y > 0.5
    {
        return Some(*b);
    }
    let c = comp?;
    let b = crate::bounds::CachedLogicalBounds::from_layout(c, ui_gt, gt);
    (b.valid && b.size.x > 0.5 && b.size.y > 0.5).then_some(b)
}

type DragStartWinQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        &'static mut SubWindowState,
        Option<&'static crate::bounds::CachedLogicalBounds>,
        Option<&'static ComputedNode>,
        Option<&'static UiGlobalTransform>,
        Option<&'static GlobalTransform>,
        Option<&'static mut crate::theme::ThemedStyle>,
    ),
>;

type DragBoundaryQuery<'w, 's> = Query<
    'w,
    's,
    (
        Option<&'static crate::bounds::CachedLogicalBounds>,
        Option<&'static ComputedNode>,
        Option<&'static UiGlobalTransform>,
        Option<&'static GlobalTransform>,
    ),
>;

fn handle_drag_start(
    mut trigger: On<'_, '_, PointerDragStart>,
    header_query: Query<'_, '_, &SubWindowHeader>,
    mut window_query: DragStartWinQuery<'_, '_>,
    drag_boundary_query: DragBoundaryQuery<'_, '_>,
    mut z_mgr: Option<ResMut<'_, super::controls::WindowZOrderManager>>,
    mut arena: Option<ResMut<'_, crate::touch::TouchGestureArena>>,
    mut commands: Commands<'_, '_>,
) {
    let Ok(header) = header_query.get(trigger.entity) else {
        return;
    };
    if let (Some(key), Some(a)) = (
        crate::touch::touch_pointer_key(trigger.pointer.id),
        arena.as_deref_mut(),
    ) && !a.claim_pointer(key, header.parent_window)
    {
        return;
    }
    trigger.propagate(false);
    let Ok((mut node, mut state, w_cached, w_comp, w_ui_gt, w_gt, style_opt)) =
        window_query.get_mut(header.parent_window)
    else {
        tracing::debug!("Skipping window drag start during teardown");
        return;
    };
    if state.display_mode == SubWindowDisplayMode::Closed {
        return;
    }
    state.is_dragging = true;
    if let Some(ref mut mgr) = z_mgr
        && let Some(next_z) = mgr.raise(header.parent_window)
    {
        commands.entity(header.parent_window).insert(next_z);
    }

    // Dragging a maximized window smoothly un-maximizes to its saved floating dimensions.
    if state.display_mode == SubWindowDisplayMode::Maximized {
        state.display_mode = SubWindowDisplayMode::Normal;
        if let Some((l, t, w, h)) = state.saved_rect.take() {
            node.position_type = PositionType::Absolute;
            node.left = Val::Px(l.max(0.0));
            node.top = Val::Px(t.max(0.0));
            node.width = Val::Px(w.max(state.min_size.x));
            node.height = Val::Px(h.max(state.min_size.y));
        }
    } else {
        match drag_boundary_query.get(state.drag_boundary) {
            Ok((b_cached, b_comp, b_ui_gt, b_gt)) => {
                if let (Some(wb), Some(bb)) = (
                    resolve_logical_bounds(w_cached, w_comp, w_ui_gt, w_gt),
                    resolve_logical_bounds(b_cached, b_comp, b_ui_gt, b_gt),
                ) {
                    let was_docked = node.position_type != PositionType::Absolute;
                    let offset = clamp_window_position(wb.min - bb.min, wb.size, bb.size);
                    node.position_type = PositionType::Absolute;
                    node.left = Val::Px(offset.x);
                    node.top = Val::Px(offset.y);
                    if was_docked || !matches!(node.width, Val::Px(_)) {
                        node.width = Val::Px(wb.size.x.max(state.min_size.x));
                    }
                    if state.display_mode != SubWindowDisplayMode::Minimized
                        && (was_docked || !matches!(node.height, Val::Px(_)))
                    {
                        node.height = Val::Px(wb.size.y.max(state.min_size.y));
                    }
                    if was_docked && let Some(mut style) = style_opt {
                        style.corner_edges = vut_core::CornerEdges::All;
                    }
                }
            }
            Err(err) => {
                tracing::trace!(
                    boundary = ?state.drag_boundary,
                    "SubWindow drag boundary unavailable on drag start: {err}"
                );
            }
        }
    }

    commands
        .entity(header.parent_window)
        .set_parent_in_place(state.drag_boundary);
}

fn handle_drag(
    mut trigger: On<'_, '_, PointerDrag>,
    ui_scale: Option<Res<'_, UiScale>>,
    mut arena: Option<ResMut<'_, crate::touch::TouchGestureArena>>,
    header_query: Query<'_, '_, &SubWindowHeader>,
    mut window_query: Query<
        '_,
        '_,
        (
            &mut Node,
            &SubWindowState,
            Option<&crate::bounds::CachedLogicalBounds>,
            Option<&ComputedNode>,
        ),
    >,
    boundaries: DragBoundaryQuery<'_, '_>,
) {
    let Ok(header) = header_query.get(trigger.entity) else {
        return;
    };
    if let (Some(key), Some(a)) = (
        crate::touch::touch_pointer_key(trigger.pointer.id),
        arena.as_deref_mut(),
    ) && !a.claim_pointer(key, header.parent_window)
    {
        return;
    }
    trigger.propagate(false);
    let Ok((mut node, state, w_cached, w_comp)) = window_query.get_mut(header.parent_window) else {
        return;
    };
    if node.position_type != PositionType::Absolute
        || state.display_mode == SubWindowDisplayMode::Closed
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
    let delta = trigger.event().delta / scale;
    if !delta.is_finite() {
        return;
    }
    let cur_left = if let Val::Px(l) = node.left { l } else { 0.0 };
    let cur_top = if let Val::Px(t) = node.top { t } else { 0.0 };
    let win_size = w_cached
        .filter(|b| b.valid)
        .map(|b| b.size)
        .or_else(|| w_comp.map(|c| c.size() * c.inverse_scale_factor()))
        .unwrap_or(state.min_size);
    let bound_size = match boundaries.get(state.drag_boundary) {
        Ok((bc, bcomp, bui, bgt)) => {
            resolve_logical_bounds(bc, bcomp, bui, bgt).map_or(Vec2::ZERO, |b| b.size)
        }
        Err(err) => {
            tracing::trace!("Window drag boundary unavailable: {err}");
            Vec2::ZERO
        }
    };
    let clamped = clamp_window_position(
        Vec2::new(cur_left + delta.x, cur_top + delta.y),
        win_size,
        bound_size,
    );
    node.left = Val::Px(clamped.x);
    node.top = Val::Px(clamped.y);
}

type DragEndWinQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Node,
        &'static mut SubWindowState,
        Option<&'static crate::bounds::CachedLogicalBounds>,
        Option<&'static ComputedNode>,
        Option<&'static UiGlobalTransform>,
        Option<&'static GlobalTransform>,
        Option<&'static crate::persistence::StateKey>,
        Option<&'static mut crate::theme::ThemedStyle>,
    ),
>;

type DragEndDockQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        Option<&'static crate::bounds::CachedLogicalBounds>,
        Option<&'static ComputedNode>,
        Option<&'static UiGlobalTransform>,
        Option<&'static GlobalTransform>,
        Option<&'static crate::persistence::StateKey>,
    ),
    With<DockAreaState>,
>;

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn handle_drag_end(
    trigger: On<'_, '_, PointerDragEnd>,
    header_query: Query<'_, '_, &SubWindowHeader>,
    mut window_query: DragEndWinQuery<'_, '_>,
    dock_query: DragEndDockQuery<'_, '_>,
    mut arena: Option<ResMut<'_, crate::touch::TouchGestureArena>>,
    mut commands: Commands<'_, '_>,
) {
    let Ok(header) = header_query.get(trigger.entity) else {
        return;
    };
    if let Some(a) = arena.as_deref_mut() {
        a.release_owner(header.parent_window);
    }
    let Ok((mut node, mut state, w_cached, w_comp, w_ui_gt, w_gt, opt_win_key, style_opt)) =
        window_query.get_mut(header.parent_window)
    else {
        tracing::debug!("Skipping window drag end docking during teardown");
        return;
    };
    state.is_dragging = false;

    let win_center_opt = resolve_logical_bounds(w_cached, w_comp, w_ui_gt, w_gt).map(|b| b.center);
    let mut best_dock: Option<Entity> = None;
    let mut best_distance = f32::MAX;

    if let Some(window_center) = win_center_opt
        && state.display_mode == SubWindowDisplayMode::Normal
    {
        for (dock_entity, d_cached, d_comp, d_ui_gt, d_gt, _) in &dock_query {
            if let Some(db) = resolve_logical_bounds(d_cached, d_comp, d_ui_gt, d_gt)
                && db.contains_point(window_center)
            {
                let dist = window_center.distance(db.center);
                if dist < best_distance {
                    best_distance = dist;
                    best_dock = Some(dock_entity);
                }
            }
        }
    }

    if let Some(dock_parent) = best_dock {
        node.position_type = PositionType::Relative;
        node.left = Val::Auto;
        node.top = Val::Auto;
        node.width = Val::Percent(100.0);
        node.height = Val::Percent(100.0);
        if let Some(mut style) = style_opt {
            style.corner_edges = vut_core::CornerEdges::None;
        }
        commands
            .entity(header.parent_window)
            .set_parent_in_place(dock_parent);

        if let Some(win_key) = opt_win_key {
            let dock_key_str = match dock_query.get(dock_parent) {
                Ok((_, _, _, _, _, k)) => k.map(|sk| sk.0.clone()),
                Err(err) => {
                    tracing::trace!("Dock parent key lookup skipped: {err}");
                    None
                }
            };
            commands.trigger(crate::persistence::SaveWindowState {
                key: win_key.0.clone(),
                state: crate::persistence::SerializedWindow {
                    is_open: true,
                    min_width: state.min_size.x,
                    min_height: state.min_size.y,
                    dock_target: dock_key_str,
                    pos_x: None,
                    pos_y: None,
                },
            });
        }
    } else if let Some(win_key) = opt_win_key {
        let px = if let Val::Px(l) = node.left {
            Some(l)
        } else {
            None
        };
        let py = if let Val::Px(t) = node.top {
            Some(t)
        } else {
            None
        };
        commands.trigger(crate::persistence::SaveWindowState {
            key: win_key.0.clone(),
            state: crate::persistence::SerializedWindow {
                is_open: true,
                min_width: state.min_size.x,
                min_height: state.min_size.y,
                dock_target: None,
                pos_x: px,
                pos_y: py,
            },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_drag_visually_aligns() {
        // If window is flush at the top left of the boundary
        // Boundary is 600px high, 600px wide. World center is (0,0)
        let bound_center = Vec2::new(0.0, 0.0);
        let bound_size = Vec2::new(600.0, 600.0);

        let win_center = Vec2::new(-250.0, 250.0);
        let win_size = Vec2::new(100.0, 100.0);

        let offset = calculate_drag_start_offset(win_center, win_size, bound_center, bound_size);

        // Being top-left flush means UI distance from left=0, distance from top=0.
        assert!((offset.x).abs() <= f32::EPSILON);
        assert!((offset.y).abs() <= f32::EPSILON);

        let win_center_2 = Vec2::new(0.0, 0.0);
        let offset_2 =
            calculate_drag_start_offset(win_center_2, win_size, bound_center, bound_size);

        // In UI, center means left=250, top=250
        assert!((offset_2.x - 250.0).abs() <= f32::EPSILON);
        assert!((offset_2.y - 250.0).abs() <= f32::EPSILON);
    }
}
