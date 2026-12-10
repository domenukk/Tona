use bevy::{
    ecs::hierarchy::ChildSpawnerCommands,
    prelude::*,
    ui::{ComputedNode, RelativeCursorPosition},
};

use crate::{
    Interaction,
    environment::VutEnvironment,
    style::{HasModifier, Modifier},
    widget::{Widget, WidgetTuple},
};

/// Split pane state component.
#[derive(Component, Debug)]
pub struct SplitPaneState {
    /// Camera entity.
    pub camera_entity: Entity,
}

/// Split divider state component.
#[derive(Component, Debug)]
pub struct SplitDividerState;

/// Split pane component.
pub struct SplitPane<C: WidgetTuple = ()> {
    /// Camera entity.
    pub camera_entity: Entity,
    /// State key.
    pub state_key: Option<String>,
    /// Modifier.
    pub modifier: Modifier,
    /// Children.
    pub children: C,
}

impl SplitPane<()> {
    /// Creates a new instance.
    #[must_use]
    pub fn new(camera_entity: Entity) -> Self {
        Self {
            camera_entity,
            state_key: None,
            modifier: Modifier::new()
                .flex_grow(1.0)
                .border(UiRect::all(Val::Px(2.0)))
                .border_color(Color::BLACK),
            children: (),
        }
    }
}

impl<C: WidgetTuple> SplitPane<C> {
    /// Children.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> SplitPane<C2> {
        SplitPane {
            camera_entity: self.camera_entity,
            state_key: self.state_key,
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
}

impl<C: WidgetTuple> HasModifier for SplitPane<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

impl<C: WidgetTuple> Widget for SplitPane<C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node::default(),
            SplitPaneState {
                camera_entity: self.camera_entity,
            },
            UiTargetCamera(self.camera_entity),
        ));

        let widget_entity = cmd.id();

        if let Some(key) = self.state_key.clone() {
            cmd.insert(crate::persistence::StateKey(key.clone()));
            cmd.observe(
                move |trigger: On<'_, '_, crate::persistence::PushSplitPaneState>,
                      children_q: Query<'_, '_, &Children>,
                      mut panes: Query<'_, '_, &mut Node, Without<SplitDividerState>>| {
                    if trigger.key != key {
                        return;
                    }
                    if let Ok(children) = children_q.get(widget_entity) {
                        let mut state_idx = 0;
                        for child in children.iter() {
                            if let Ok(mut node) = panes.get_mut(child)
                                && let Some(&flex_grow) =
                                    trigger.state.segment_flex_grows.get(state_idx)
                                && flex_grow.is_finite()
                                && flex_grow >= 0.0
                            {
                                node.flex_grow = flex_grow;
                                state_idx += 1;
                            }
                        }
                    }
                },
            );
        }

        self.modifier.apply(&mut cmd);
        cmd.with_children(|p| {
            self.children.spawn_all(p, env);
        });
        widget_entity
    }
}

/// Split divider component.
#[derive(Debug)]
pub struct SplitDivider {
    /// Modifier.
    pub modifier: Modifier,
}

impl Default for SplitDivider {
    fn default() -> Self {
        Self::new()
    }
}

impl SplitDivider {
    /// Creates a new instance.
    #[must_use]
    pub fn new() -> Self {
        Self {
            modifier: Modifier::new()
                .width(Val::Px(4.0))
                .height(Val::Percent(100.0)),
        }
    }
}

impl HasModifier for SplitDivider {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

#[derive(Default, Clone, Copy)]
struct PaneResizeUpdate {
    width: Option<Val>,
    height: Option<Val>,
    flex_grow: Option<f32>,
}

/// Minimum pixel span (`px`) preserved on either side of a dragged [`SplitDivider`].
const MIN_SPLIT_SEGMENT_PX: f32 = 48.0;
/// Minimum positive `flex_grow` weight preserved during divider dragging.
const MIN_SPLIT_FLEX_GROW: f32 = 0.02;

fn compute_pane_resize(
    node: &Node,
    is_row: bool,
    signed_delta: Vec2,
    parent_size: Vec2,
    grow_scale: f32,
) -> PaneResizeUpdate {
    let mut update = PaneResizeUpdate::default();
    let axis_span = if is_row { parent_size.x } else { parent_size.y };
    let axis_delta = if is_row {
        signed_delta.x
    } else {
        signed_delta.y
    };
    if !axis_delta.is_finite() {
        return update;
    }
    if node.flex_grow > 0.0 {
        if axis_span > 1.0 && grow_scale > 0.0 {
            let grow_delta = (axis_delta / axis_span) * grow_scale;
            update.flex_grow = Some((node.flex_grow + grow_delta).max(MIN_SPLIT_FLEX_GROW));
        }
    } else if is_row {
        match node.width {
            Val::Px(p) => update.width = Some(Val::Px((p + axis_delta).max(MIN_SPLIT_SEGMENT_PX))),
            Val::Percent(p) if axis_span > 1.0 => {
                update.width = Some(Val::Percent(
                    (p + axis_delta / axis_span * 100.0).clamp(5.0, 95.0),
                ));
            }
            _ => {}
        }
    } else {
        match node.height {
            Val::Px(p) => {
                update.height = Some(Val::Px((p + axis_delta).max(MIN_SPLIT_SEGMENT_PX)));
            }
            Val::Percent(p) if axis_span > 1.0 => {
                update.height = Some(Val::Percent(
                    (p + axis_delta / axis_span * 100.0).clamp(5.0, 95.0),
                ));
            }
            _ => {}
        }
    }
    update
}

const fn apply_pane_resize(node: &mut Node, update: PaneResizeUpdate) {
    if let Some(g) = update.flex_grow {
        node.flex_grow = g;
    }
    if let Some(w) = update.width {
        node.width = w;
    }
    if let Some(h) = update.height {
        node.height = h;
    }
}

fn save_split_pane_state(
    parent: Entity,
    siblings: &Children,
    state_keys: &Query<'_, '_, &crate::persistence::StateKey>,
    nodes: &Query<'_, '_, (&mut Node, &ComputedNode)>,
    commands: &mut Commands<'_, '_>,
) {
    let Ok(key) = state_keys.get(parent) else {
        return;
    };
    let mut segment_flex_grows = Vec::new();
    for child in siblings.iter() {
        if let Ok((node, _)) = nodes.get(child)
            && node.flex_grow > 0.0
        {
            segment_flex_grows.push(node.flex_grow);
        }
    }
    commands.trigger(crate::persistence::SaveSplitPaneState {
        key: key.0.clone(),
        state: crate::persistence::SerializedSplitPane { segment_flex_grows },
    });
}

/// Internal system parameter bundling split-pane hierarchy and node queries.
#[derive(bevy::ecs::system::SystemParam)]
pub struct SplitResizeCtx<'w, 's> {
    parents: Query<'w, 's, &'static ChildOf>,
    state_keys: Query<'w, 's, &'static crate::persistence::StateKey>,
    children: Query<'w, 's, &'static Children>,
    dividers: Query<'w, 's, (), With<SplitDividerState>>,
    nodes: Query<'w, 's, (&'static mut Node, &'static ComputedNode)>,
}

impl core::fmt::Debug for SplitResizeCtx<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SplitResizeCtx").finish_non_exhaustive()
    }
}

impl SplitResizeCtx<'_, '_> {
    /// Returns `true` when `entity` is a [`SplitDivider`].
    #[must_use]
    pub fn is_divider(&self, entity: Entity) -> bool {
        self.dividers.contains(entity)
    }
}

/// Applies a logical UI delta to the sibling panes adjacent to `divider_entity`.
pub(super) fn resize_adjacent_panes(
    divider_entity: Entity,
    raw_logical_delta: Vec2,
    ui_scale: f32,
    ctx: &mut SplitResizeCtx<'_, '_>,
    commands: &mut Commands<'_, '_>,
) {
    let Ok(parent_ref) = ctx.parents.get(divider_entity) else {
        return;
    };
    let parent = parent_ref.parent();
    let Ok(siblings) = ctx.children.get(parent) else {
        return;
    };
    let Some(my_index) = siblings.iter().position(|e| e == divider_entity) else {
        return;
    };
    let Some(prev_index) = my_index.checked_sub(1) else {
        return;
    };
    let (Some(&e1), Some(&e2)) = (siblings.get(prev_index), siblings.get(my_index + 1)) else {
        return;
    };

    let (is_row, dir_sign, parent_logical_size) =
        if let Ok((p_node, p_comp)) = ctx.nodes.get(parent) {
            let row = matches!(
                p_node.flex_direction,
                FlexDirection::Row | FlexDirection::RowReverse
            );
            let sign = match p_node.flex_direction {
                FlexDirection::RowReverse | FlexDirection::ColumnReverse => -1.0_f32,
                FlexDirection::Row | FlexDirection::Column => 1.0_f32,
            };
            let inv = p_comp.inverse_scale_factor();
            let mut logical = if inv.is_finite() && inv > 0.0 {
                p_comp.size() * inv
            } else {
                p_comp.size()
            };
            if logical.x <= 1.0
                && logical.y <= 1.0
                && let Ok(grand_ref) = ctx.parents.get(parent)
                && let Ok((_, g_comp)) = ctx.nodes.get(grand_ref.parent())
            {
                let g_inv = g_comp.inverse_scale_factor();
                logical = if g_inv.is_finite() && g_inv > 0.0 {
                    g_comp.size() * g_inv
                } else {
                    g_comp.size()
                };
            }
            (row, sign, logical)
        } else {
            (true, 1.0, Vec2::ZERO)
        };

    let safe_ui_scale = if ui_scale.is_finite() && ui_scale > 0.01 {
        ui_scale
    } else {
        1.0
    };
    let delta = (raw_logical_delta / safe_ui_scale) * dir_sign;

    let mut total_grow = 0.0_f32;
    for child in siblings.iter() {
        if !ctx.dividers.contains(child)
            && let Ok((n, _)) = ctx.nodes.get(child)
            && n.flex_grow.is_finite()
            && n.flex_grow > 0.0
        {
            total_grow += n.flex_grow;
        }
    }

    // Clamp symmetric flex_grow exchange so total_grow stays strictly conserved even at bounds.
    if let (Ok((n1, _)), Ok((n2, _))) = (ctx.nodes.get(e1), ctx.nodes.get(e2))
        && n1.flex_grow > 0.0
        && n2.flex_grow > 0.0
    {
        let span = if is_row {
            parent_logical_size.x
        } else {
            parent_logical_size.y
        };
        let d_axis = if is_row { delta.x } else { delta.y };
        if span > 1.0 && total_grow > 0.0 && d_axis.is_finite() {
            let raw_dg = (d_axis / span) * total_grow;
            let clamped_dg = raw_dg.clamp(
                MIN_SPLIT_FLEX_GROW - n1.flex_grow,
                n2.flex_grow - MIN_SPLIT_FLEX_GROW,
            );
            let next_g1 = n1.flex_grow + clamped_dg;
            let next_g2 = n2.flex_grow - clamped_dg;
            if let Ok((mut m1, _)) = ctx.nodes.get_mut(e1) {
                m1.flex_grow = next_g1;
            }
            if let Ok((mut m2, _)) = ctx.nodes.get_mut(e2) {
                m2.flex_grow = next_g2;
            }
            save_split_pane_state(parent, siblings, &ctx.state_keys, &ctx.nodes, commands);
        }
        return;
    }

    let prev_update = match ctx.nodes.get(e1) {
        Ok((n1, _)) => Some(compute_pane_resize(
            n1,
            is_row,
            delta,
            parent_logical_size,
            total_grow,
        )),
        Err(err) => {
            tracing::trace!(?e1, "Split pane prev resize skipped: {err}");
            None
        }
    };
    let next_update = match ctx.nodes.get(e2) {
        Ok((n2, _)) => Some(compute_pane_resize(
            n2,
            is_row,
            -delta,
            parent_logical_size,
            total_grow,
        )),
        Err(err) => {
            tracing::trace!(?e2, "Split pane next resize skipped: {err}");
            None
        }
    };

    if let Some(update) = prev_update
        && let Ok((mut n1, _)) = ctx.nodes.get_mut(e1)
    {
        apply_pane_resize(&mut n1, update);
    }
    if let Some(update) = next_update
        && let Ok((mut n2, _)) = ctx.nodes.get_mut(e2)
    {
        apply_pane_resize(&mut n2, update);
    }

    save_split_pane_state(parent, siblings, &ctx.state_keys, &ctx.nodes, commands);
}

fn on_split_divider_drag_start(
    mut trigger: On<'_, '_, PointerDragStart>,
    mut arena: Option<ResMut<'_, crate::touch::TouchGestureArena>>,
) {
    if let (Some(key), Some(a)) = (
        crate::touch::touch_pointer_key(trigger.pointer.id),
        arena.as_deref_mut(),
    ) && !a.claim_pointer(key, trigger.entity)
    {
        return;
    }
    trigger.propagate(false);
}

fn on_split_divider_drag(
    mut trigger: On<'_, '_, PointerDrag>,
    ui_scale: Option<Res<'_, UiScale>>,
    mut arena: Option<ResMut<'_, crate::touch::TouchGestureArena>>,
    mut ctx: SplitResizeCtx<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    if let (Some(key), Some(a)) = (
        crate::touch::touch_pointer_key(trigger.pointer.id),
        arena.as_deref_mut(),
    ) && !a.claim_pointer(key, trigger.entity)
    {
        return;
    }
    trigger.propagate(false);
    let scale = ui_scale.map_or(1.0, |s| s.0);
    resize_adjacent_panes(
        trigger.entity,
        trigger.delta,
        scale,
        &mut ctx,
        &mut commands,
    );
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
fn on_split_divider_drag_end(
    trigger: On<'_, '_, PointerDragEnd>,
    mut arena: Option<ResMut<'_, crate::touch::TouchGestureArena>>,
) {
    if let Some(a) = arena.as_deref_mut() {
        a.release_owner(trigger.entity);
    }
}

impl Widget for SplitDivider {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node::default(),
            SplitDividerState,
            Interaction::None,
            RelativeCursorPosition::default(),
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Separator)
                .label("Resize split pane"),
            crate::touch::TouchTargetMinimum {
                pointer_min: Vec2::new(4.0, 24.0),
                touch_min: Vec2::new(24.0, vut_core::MIN_TOUCH_TARGET_PX),
            },
            crate::focus::next_auto_tab_index(),
        ));

        self.modifier.apply(&mut cmd);
        let idle_bg = Color::srgba(0.68, 0.74, 0.84, 0.22);
        cmd.insert((
            BackgroundColor(idle_bg),
            bevy::window::CursorIcon::System(bevy::window::SystemCursorIcon::ColResize),
            crate::animations::InteractionSpring {
                hover_scale: 1.0,
                press_scale: 1.0,
                press_y: 0.0,
                stiffness: 300.0,
                damping: 20.0,
                vel_scale: 0.0,
                vel_y: 0.0,
            },
        ));

        let divider_id = cmd.id();

        // Hover highlight: brighten divider subtly on hover
        cmd.observe(
            move |_: On<'_, '_, PointerOver>, mut bg_q: Query<'_, '_, &mut BackgroundColor>| {
                if let Ok(mut bg) = bg_q.get_mut(divider_id) {
                    bg.0 = Color::srgba(0.75, 0.84, 0.96, 0.52);
                }
            },
        );

        // Reset on hover out
        cmd.observe(
            move |_: On<'_, '_, PointerOut>, mut bg_q: Query<'_, '_, &mut BackgroundColor>| {
                if let Ok(mut bg) = bg_q.get_mut(divider_id) {
                    bg.0 = idle_bg;
                }
            },
        );

        cmd.observe(on_split_divider_drag_start)
            .observe(on_split_divider_drag)
            .observe(on_split_divider_drag_end);
        divider_id
    }
}
impl<C: WidgetTuple> core::fmt::Debug for SplitPane<C> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SplitPane")
            .field("camera_entity", &self.camera_entity)
            .field("modifier", &self.modifier)
            .finish_non_exhaustive()
    }
}
