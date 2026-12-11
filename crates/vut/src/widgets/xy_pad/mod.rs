use bevy::{
    ecs::hierarchy::ChildSpawnerCommands, input::touch::Touches, prelude::*,
    ui::RelativeCursorPosition,
};

use crate::{
    Button, Interaction,
    accessibility::A11yNode,
    environment::VutEnvironment,
    focus::{FocusManager, next_auto_tab_index, reveal_focus_visible, set_focus_from_pointer},
    signals::SignalCommandsExt,
    style::{HasModifier, Modifier},
    theme::TactilePalette,
    touch::{TouchGestureArena, is_touch_visible, window_node_rect},
    widget::Widget,
    widgets::UserManipulating,
};

const XYPAD_CENTER_COORD: f32 = 0.5;
const XYPAD_KEY_STEP: f32 = 0.02;
const XYPAD_KEY_FINE_STEP: f32 = 0.0025;
const XYPAD_CURSOR_SIZE_PX: f32 = 12.0;
const XYPAD_CURSOR_HALF_PX: f32 = XYPAD_CURSOR_SIZE_PX * 0.5;

/// An interactive XY pad widget.
#[derive(Debug)]
pub struct XyPad {
    /// Bind x.
    pub bind_x: Option<Entity>,
    /// Bind y.
    pub bind_y: Option<Entity>,
    /// Minimum x.
    pub min_x: f32,
    /// Maximum x.
    pub max_x: f32,
    /// Minimum y.
    pub min_y: f32,
    /// Maximum y.
    pub max_y: f32,
    /// Modifier.
    pub modifier: Modifier,
}

impl XyPad {
    /// Creates a new instance.
    #[must_use]
    pub fn new() -> Self {
        let modifier = Modifier::new()
            .size(Val::Px(150.0), Val::Px(150.0))
            .margin(UiRect::all(Val::Px(5.0)))
            .corner_radius(8.0)
            .border(UiRect::all(Val::Px(2.0)))
            .bg(Color::from(TactilePalette::InsetGrey))
            .border_color(Color::from(TactilePalette::ChassisDark));

        Self {
            bind_x: None,
            bind_y: None,
            min_x: 0.0,
            max_x: 1.0,
            min_y: 0.0,
            max_y: 1.0,
            modifier,
        }
    }

    /// Bounds.
    #[must_use]
    pub const fn bounds(mut self, min_x: f32, max_x: f32, min_y: f32, max_y: f32) -> Self {
        self.min_x = min_x;
        self.max_x = max_x;
        self.min_y = min_y;
        self.max_y = max_y;
        self
    }

    /// Bind.
    #[must_use]
    pub const fn bind(mut self, sig_x: Entity, sig_y: Entity) -> Self {
        self.bind_x = Some(sig_x);
        self.bind_y = Some(sig_y);
        self
    }
}

impl Default for XyPad {
    fn default() -> Self {
        Self::new()
    }
}

impl HasModifier for XyPad {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

/// Converts Bevy 0.20 `RelativeCursorPosition::normalized` coordinates to `[0.0, 1.0]` XY values.
///
/// Maps center-origin `[-0.5, +0.5]` (`(-0.5, -0.5)` top-left, `(+0.5, +0.5)` bottom-right)
/// onto left-to-right `x` and bottom-to-top `y`.
#[must_use]
pub const fn normalized_cursor_to_xy(pos: Vec2) -> Vec2 {
    Vec2::new((pos.x + 0.5).clamp(0.0, 1.0), (0.5 - pos.y).clamp(0.0, 1.0))
}

/// XY pad state component.
#[derive(Component, Debug)]
pub struct XyPadState {
    /// X.
    pub x: f32,
    /// Y.
    pub y: f32,
    /// Is dragging.
    pub is_dragging: bool,
}

/// XY pad cursor component.
#[derive(Component, Debug)]
pub struct XyPadCursor;

/// Stores bound signal entities and axis ranges for an [`XyPad`] widget.
#[derive(Component, Debug, Clone, Copy)]
pub struct XyPadBindSignals {
    /// Bind x.
    pub bind_x: Option<Entity>,
    /// Bind y.
    pub bind_y: Option<Entity>,
    /// Minimum x.
    pub min_x: f32,
    /// Maximum x.
    pub max_x: f32,
    /// Minimum y.
    pub min_y: f32,
    /// Maximum y.
    pub max_y: f32,
}

impl XyPadBindSignals {
    fn emit(&self, commands: &mut Commands<'_, '_>, x: f32, y: f32) {
        if let Some(bx) = self.bind_x {
            let val_x = self.min_x + x * (self.max_x - self.min_x);
            if val_x.is_finite() {
                commands.set_signal(bx, val_x);
            }
        }
        if let Some(by) = self.bind_y {
            let val_y = self.min_y + y * (self.max_y - self.min_y);
            if val_y.is_finite() {
                commands.set_signal(by, val_y);
            }
        }
    }
}

fn sync_xypad_a11y(a11y_opt: Option<Mut<'_, A11yNode>>, x: f32, y: f32) {
    use core::fmt::Write as _;

    let Some(mut a11y) = a11y_opt else {
        return;
    };
    let mut stack = crate::widgets::StackFmt::<48>::new();
    match write!(&mut stack, "{x:.2}, {y:.2}") {
        Ok(()) => crate::widgets::sync_a11y_value_str(&mut a11y, None, stack.as_str()),
        Err(err) => {
            tracing::trace!("StackFmt overflow for XyPad ({x}, {y}): {err}");
            let heap = format!("{x:.2}, {y:.2}");
            crate::widgets::sync_a11y_value_str(&mut a11y, None, heap.as_str());
        }
    }
}

fn apply_xypad_pointer_sample(
    entity: Entity,
    q_rel: &Query<'_, '_, &RelativeCursorPosition>,
    q_state: &mut Query<'_, '_, (&mut XyPadState, Option<&mut A11yNode>)>,
    bindings: XyPadBindSignals,
    require_dragging: bool,
    commands: &mut Commands<'_, '_>,
) {
    if let Ok(rel) = q_rel.get(entity)
        && let Some(pos) = rel.normalized
        && let Ok((mut state, a11y_opt)) = q_state.get_mut(entity)
        && (!require_dragging || state.is_dragging)
    {
        let xy = normalized_cursor_to_xy(pos);
        let changed = state.as_ref().x.to_bits() != xy.x.to_bits()
            || state.as_ref().y.to_bits() != xy.y.to_bits();
        if changed || (!require_dragging && !state.as_ref().is_dragging) {
            state.x = xy.x;
            state.y = xy.y;
            if !require_dragging {
                state.is_dragging = true;
            }
        }
        if changed {
            sync_xypad_a11y(a11y_opt, xy.x, xy.y);
            bindings.emit(commands, xy.x, xy.y);
        }
    }
}

fn attach_xypad_observers(
    cmd: &mut EntityCommands<'_>,
    entity: Entity,
    bindings: XyPadBindSignals,
) {
    cmd.observe(
        move |mut trigger: On<'_, '_, PointerPress>,
              q_rel: Query<'_, '_, &RelativeCursorPosition>,
              mut q_state: Query<'_, '_, (&mut XyPadState, Option<&mut A11yNode>)>,
              focus_manager: Option<ResMut<'_, FocusManager>>,
              mut commands: Commands<'_, '_>| {
            trigger.propagate(false);
            if let Some(mut fm) = focus_manager {
                crate::focus::set_focus_from_pointer(&mut fm, &mut commands, entity);
            }
            apply_xypad_pointer_sample(
                entity,
                &q_rel,
                &mut q_state,
                bindings,
                false,
                &mut commands,
            );
        },
    );

    cmd.observe(
        move |_: On<'_, '_, PointerRelease>, mut q_state: Query<'_, '_, &mut XyPadState>| {
            if let Ok(mut state) = q_state.get_mut(entity)
                && state.as_ref().is_dragging
            {
                state.is_dragging = false;
            }
        },
    );

    cmd.observe(
        move |mut trigger: On<'_, '_, PointerDragStart>,
              q_rel: Query<'_, '_, &RelativeCursorPosition>,
              mut q_state: Query<'_, '_, (&mut XyPadState, Option<&mut A11yNode>)>,
              mut commands: Commands<'_, '_>| {
            trigger.propagate(false);
            apply_xypad_pointer_sample(
                entity,
                &q_rel,
                &mut q_state,
                bindings,
                false,
                &mut commands,
            );
        },
    );

    cmd.observe(
        move |mut trigger: On<'_, '_, PointerDrag>,
              q_rel: Query<'_, '_, &RelativeCursorPosition>,
              mut q_state: Query<'_, '_, (&mut XyPadState, Option<&mut A11yNode>)>,
              mut commands: Commands<'_, '_>| {
            trigger.propagate(false);
            apply_xypad_pointer_sample(entity, &q_rel, &mut q_state, bindings, true, &mut commands);
        },
    );

    cmd.observe(
        move |_: On<'_, '_, PointerDragEnd>, mut q_state: Query<'_, '_, &mut XyPadState>| {
            if let Ok(mut state) = q_state.get_mut(entity)
                && state.as_ref().is_dragging
            {
                state.is_dragging = false;
            }
        },
    );
}

impl Widget for XyPad {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, _: &VutEnvironment) -> Entity {
        let bindings = XyPadBindSignals {
            bind_x: self.bind_x,
            bind_y: self.bind_y,
            min_x: self.min_x,
            max_x: self.max_x,
            min_y: self.min_y,
            max_y: self.max_y,
        };
        let mut cmd = parent.spawn((
            Node::default(),
            Button,
            XyPadState {
                x: 0.5,
                y: 0.5,
                is_dragging: false,
            },
            bindings,
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Slider)
                .label("XY Pad")
                .value("0.50, 0.50"),
            crate::touch::TouchTargetMinimum {
                pointer_min: Vec2::splat(64.0),
                touch_min: Vec2::splat(96.0),
            },
            next_auto_tab_index(),
            Interaction::None,
            RelativeCursorPosition::default(),
        ));

        let final_modifier = self.modifier;
        final_modifier.apply(&mut cmd);

        let entity = cmd.id();

        // Cursor (Handle)
        cmd.with_children(|inner| {
            let mut inner_cmd = inner.spawn((
                Node {
                    width: Val::Px(XYPAD_CURSOR_SIZE_PX),
                    height: Val::Px(XYPAD_CURSOR_SIZE_PX),
                    position_type: PositionType::Absolute,
                    left: Val::Percent(50.0),
                    top: Val::Percent(50.0),
                    margin: UiRect {
                        left: Val::Px(-XYPAD_CURSOR_HALF_PX),
                        top: Val::Px(-XYPAD_CURSOR_HALF_PX),
                        ..UiRect::ZERO
                    },
                    ..default()
                },
                Pickable::IGNORE,
                XyPadCursor,
            ));
            let inner_mod = Modifier::new()
                .corner_radius(6.0)
                .bg(Color::from(TactilePalette::SafetyOrange));
            inner_mod.apply(&mut inner_cmd);
        });

        attach_xypad_observers(&mut cmd, entity, bindings);

        entity
    }
}

/// Updates [`XyPad`] cursor positions strictly when [`XyPadState`] changes (`0 ns` when idle).
pub fn update_xypad_visuals(
    q_pad: Query<'_, '_, (&XyPadState, &Children), Changed<XyPadState>>,
    mut q_cursor: Query<'_, '_, &mut Node, With<XyPadCursor>>,
) {
    for (state, children) in q_pad.iter() {
        let safe_x = if state.x.is_finite() {
            state.x.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let safe_y = if state.y.is_finite() {
            state.y.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let next_left = Val::Percent(safe_x * 100.0);
        let next_top = Val::Percent((1.0 - safe_y) * 100.0);
        for child in children.iter() {
            if let Ok(mut cursor_node) = q_cursor.get_mut(child)
                && (cursor_node.as_ref().left != next_left || cursor_node.as_ref().top != next_top)
            {
                cursor_node.left = next_left;
                cursor_node.top = next_top;
            }
        }
    }
}

fn point_in_rect(pos: Vec2, top_left: Vec2, size: Vec2) -> bool {
    pos.is_finite()
        && pos.x >= top_left.x
        && pos.x <= top_left.x + size.x
        && pos.y >= top_left.y
        && pos.y <= top_left.y + size.y
}

type XyPadControlQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut XyPadState,
        Option<&'static XyPadBindSignals>,
        Option<&'static UiGlobalTransform>,
        Option<&'static ComputedNode>,
        Option<&'static mut A11yNode>,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
>;

fn apply_xypad_touches(
    touches: &Touches,
    ui_scale: Option<&UiScale>,
    mut arena: Option<&mut TouchGestureArena>,
    mut focus_manager: Option<&mut FocusManager>,
    pads: &mut XyPadControlQuery<'_, '_>,
    commands: &mut Commands<'_, '_>,
) {
    for (entity, mut state, bind, ugt_opt, computed_opt, a11y_opt, node_opt, vis_opt) in pads {
        if !is_touch_visible(node_opt, vis_opt) {
            if state.as_ref().is_dragging {
                state.is_dragging = false;
                commands.entity(entity).try_remove::<UserManipulating>();
                if let Some(ar) = arena.as_deref_mut() {
                    ar.release_owner(entity);
                }
            }
            continue;
        }
        let (Some(ugt), Some(computed)) = (ugt_opt, computed_opt) else {
            continue;
        };
        let Some((top_left, logical_size)) = window_node_rect(computed, ugt, ui_scale) else {
            continue;
        };
        let matched = touches.iter().find(|touch| {
            let key = vut_core::PointerIdKey(touch.id());
            if let Some(ar) = arena.as_deref() {
                if ar.is_claimed_by_other(key, entity) {
                    return false;
                }
                if ar.owner_of(key) == Some(entity) {
                    return true;
                }
            }
            point_in_rect(touch.start_position(), top_left, logical_size)
        });
        if let Some(touch) = matched {
            let key = vut_core::PointerIdKey(touch.id());
            if let Some(ar) = arena.as_deref_mut()
                && !ar.claim_pointer(key, entity)
            {
                continue;
            }
            let uv = ((touch.position() - top_left) / logical_size).clamp(Vec2::ZERO, Vec2::ONE);
            let (next_x, next_y) = (uv.x, (1.0 - uv.y).clamp(0.0, 1.0));
            if touches.just_pressed(touch.id())
                && let Some(fm) = focus_manager.as_deref_mut()
            {
                set_focus_from_pointer(fm, commands, entity);
            }
            let coord_changed = state.as_ref().x.to_bits() != next_x.to_bits()
                || state.as_ref().y.to_bits() != next_y.to_bits();
            let was_dragging = state.as_ref().is_dragging;
            if coord_changed || !was_dragging {
                let s = state.as_mut();
                s.x = next_x;
                s.y = next_y;
                s.is_dragging = true;
            }
            if !was_dragging {
                commands.entity(entity).try_insert(UserManipulating);
            }
            if coord_changed {
                sync_xypad_a11y(a11y_opt, next_x, next_y);
                if let Some(b) = bind {
                    b.emit(commands, next_x, next_y);
                }
            }
        } else if state.as_ref().is_dragging
            && (touches.any_just_released() || touches.any_just_canceled())
        {
            // Keep `TouchGestureArena` claim alive through the rest of this `Update` tick so
            // sibling `ScrollView`/`Carousel` ignore the matching `DragEnded`; swept next frame.
            let released = touches
                .iter_just_released()
                .chain(touches.iter_just_canceled())
                .any(|touch| {
                    let key = vut_core::PointerIdKey(touch.id());
                    arena
                        .as_deref()
                        .is_some_and(|ar| ar.owner_of(key) == Some(entity))
                        || point_in_rect(touch.start_position(), top_left, logical_size)
                });
            if released {
                state.is_dragging = false;
                commands.entity(entity).try_remove::<UserManipulating>();
            }
        }
    }
}

fn apply_xypad_keyboard(
    focused_ent: Entity,
    kb: &ButtonInput<KeyCode>,
    focus_manager: Option<&mut FocusManager>,
    pads: &mut XyPadControlQuery<'_, '_>,
    commands: &mut Commands<'_, '_>,
) {
    let Ok((_, mut state, bind, _, _, a11y_opt, _, _)) = pads.get_mut(focused_ent) else {
        return;
    };
    if let Some(fm) = focus_manager {
        reveal_focus_visible(fm);
    }
    let step = if kb.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]) {
        XYPAD_KEY_FINE_STEP
    } else {
        XYPAD_KEY_STEP
    };
    let base_x = if state.as_ref().x.is_finite() {
        state.as_ref().x.clamp(0.0, 1.0)
    } else {
        XYPAD_CENTER_COORD
    };
    let base_y = if state.as_ref().y.is_finite() {
        state.as_ref().y.clamp(0.0, 1.0)
    } else {
        XYPAD_CENTER_COORD
    };
    let (x, y) = if kb.just_pressed(KeyCode::Home) {
        (XYPAD_CENTER_COORD, XYPAD_CENTER_COORD)
    } else {
        let mut next_x = base_x;
        let mut next_y = base_y;
        if kb.just_pressed(KeyCode::ArrowLeft) {
            next_x = (next_x - step).clamp(0.0, 1.0);
        }
        if kb.just_pressed(KeyCode::ArrowRight) {
            next_x = (next_x + step).clamp(0.0, 1.0);
        }
        if kb.just_pressed(KeyCode::ArrowUp) {
            next_y = (next_y + step).clamp(0.0, 1.0);
        }
        if kb.just_pressed(KeyCode::ArrowDown) {
            next_y = (next_y - step).clamp(0.0, 1.0);
        }
        (next_x, next_y)
    };
    if state.as_ref().x.to_bits() != x.to_bits() || state.as_ref().y.to_bits() != y.to_bits() {
        let s = state.as_mut();
        s.x = x;
        s.y = y;
        sync_xypad_a11y(a11y_opt, x, y);
        if let Some(b) = bind {
            b.emit(commands, x, y);
        }
    }
}

/// Handles multi-touch tracking (with exclusive [`TouchGestureArena`] capture so vertical/diagonal
/// finger drags never scroll parent containers) and focused keyboard arrow/`Home` control.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_xypad_touch_and_keyboard(
    touches: Option<Res<'_, Touches>>,
    ui_scale: Option<Res<'_, UiScale>>,
    mut arena: Option<ResMut<'_, TouchGestureArena>>,
    keyboard: Option<Res<'_, ButtonInput<KeyCode>>>,
    mut focus_manager: Option<ResMut<'_, FocusManager>>,
    mut pads: XyPadControlQuery<'_, '_>,
    mut commands: Commands<'_, '_>,
) {
    let has_touch = touches.as_deref().is_some_and(|t| {
        t.iter().next().is_some() || t.any_just_released() || t.any_just_canceled()
    });
    let has_nav = keyboard.as_deref().is_some_and(|kb| {
        kb.any_just_pressed([
            KeyCode::ArrowLeft,
            KeyCode::ArrowRight,
            KeyCode::ArrowUp,
            KeyCode::ArrowDown,
            KeyCode::Home,
        ])
    });
    if !has_touch && !has_nav {
        return;
    }

    let focused = focus_manager.as_deref().and_then(|fm| fm.focused_entity);

    if has_touch && let Some(t) = touches.as_deref() {
        apply_xypad_touches(
            t,
            ui_scale.as_deref(),
            arena.as_deref_mut(),
            focus_manager.as_deref_mut(),
            &mut pads,
            &mut commands,
        );
    }

    if has_nav
        && let Some(focused_ent) = focused
        && let Some(kb) = keyboard.as_deref()
    {
        apply_xypad_keyboard(
            focused_ent,
            kb,
            focus_manager.as_deref_mut(),
            &mut pads,
            &mut commands,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalized_cursor_maps_center_origin_to_unit_xy() {
        assert_eq!(
            normalized_cursor_to_xy(Vec2::new(0.0, 0.0)),
            Vec2::new(0.5, 0.5)
        );
        assert_eq!(
            normalized_cursor_to_xy(Vec2::new(-0.5, -0.5)),
            Vec2::new(0.0, 1.0)
        );
        assert_eq!(
            normalized_cursor_to_xy(Vec2::new(0.5, 0.5)),
            Vec2::new(1.0, 0.0)
        );
        assert_eq!(
            normalized_cursor_to_xy(Vec2::new(-0.5, 0.5)),
            Vec2::new(0.0, 0.0)
        );
        assert_eq!(
            normalized_cursor_to_xy(Vec2::new(0.5, -0.5)),
            Vec2::new(1.0, 1.0)
        );
        assert_eq!(
            normalized_cursor_to_xy(Vec2::new(-1.5, 2.0)),
            Vec2::new(0.0, 0.0)
        );
    }

    #[test]
    fn update_xypad_visuals_places_top_right_at_100_0_percent() {
        let mut app = App::new();
        app.add_systems(Update, update_xypad_visuals);

        let cursor = app.world_mut().spawn((Node::default(), XyPadCursor)).id();
        app.world_mut()
            .spawn(XyPadState {
                x: 1.0,
                y: 1.0,
                is_dragging: false,
            })
            .add_child(cursor);

        app.update();
        let node = app.world().get::<Node>(cursor).unwrap();
        assert_eq!(node.left, Val::Percent(100.0));
        assert_eq!(node.top, Val::Percent(0.0));
    }
}
