use bevy::{
    ecs::hierarchy::ChildSpawnerCommands, input::touch::Touches, prelude::*,
    ui::RelativeCursorPosition,
};

use crate::{
    Button, Interaction,
    environment::VutEnvironment,
    focus::{FocusManager, next_auto_tab_index, set_focus},
    signals::SignalCommandsExt,
    style::{HasModifier, Modifier},
    theme::TactilePalette,
    widget::Widget,
};

const XYPAD_HALF_SCALE: f32 = 0.5;
const XYPAD_CENTER_COORD: f32 = 0.5;
const XYPAD_KEY_STEP: f32 = 0.02;
const XYPAD_KEY_FINE_STEP: f32 = 0.0025;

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

fn apply_xypad_pointer_sample(
    entity: Entity,
    q_rel: &Query<'_, '_, &RelativeCursorPosition>,
    q_state: &mut Query<'_, '_, &mut XyPadState>,
    bindings: XyPadBindSignals,
    require_dragging: bool,
    commands: &mut Commands<'_, '_>,
) {
    if let Ok(rel) = q_rel.get(entity)
        && let Some(pos) = rel.normalized
        && let Ok(mut state) = q_state.get_mut(entity)
        && (!require_dragging || state.is_dragging)
    {
        let xy = normalized_cursor_to_xy(pos);
        state.x = xy.x;
        state.y = xy.y;
        if !require_dragging {
            state.is_dragging = true;
        }
        if let Some(bx) = bindings.bind_x {
            commands.set_signal(
                bx,
                bindings.min_x + state.x * (bindings.max_x - bindings.min_x),
            );
        }
        if let Some(by) = bindings.bind_y {
            commands.set_signal(
                by,
                bindings.min_y + state.y * (bindings.max_y - bindings.min_y),
            );
        }
    }
}

fn attach_xypad_observers(
    cmd: &mut EntityCommands<'_>,
    entity: Entity,
    bindings: XyPadBindSignals,
) {
    cmd.observe(
        move |_: On<'_, '_, PointerPress>,
              q_rel: Query<'_, '_, &RelativeCursorPosition>,
              mut q_state: Query<'_, '_, &mut XyPadState>,
              focus_manager: Option<ResMut<'_, FocusManager>>,
              mut commands: Commands<'_, '_>| {
            if let Some(mut fm) = focus_manager {
                set_focus(&mut fm, &mut commands, entity);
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
            if let Ok(mut state) = q_state.get_mut(entity) {
                state.is_dragging = false;
            }
        },
    );

    cmd.observe(
        move |_: On<'_, '_, PointerDragStart>,
              q_rel: Query<'_, '_, &RelativeCursorPosition>,
              mut q_state: Query<'_, '_, &mut XyPadState>,
              mut commands: Commands<'_, '_>| {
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
        move |_: On<'_, '_, PointerDrag>,
              q_rel: Query<'_, '_, &RelativeCursorPosition>,
              mut q_state: Query<'_, '_, &mut XyPadState>,
              mut commands: Commands<'_, '_>| {
            apply_xypad_pointer_sample(entity, &q_rel, &mut q_state, bindings, true, &mut commands);
        },
    );

    cmd.observe(
        move |_: On<'_, '_, PointerDragEnd>, mut q_state: Query<'_, '_, &mut XyPadState>| {
            if let Ok(mut state) = q_state.get_mut(entity) {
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
                    width: Val::Px(12.0),
                    height: Val::Px(12.0),
                    position_type: PositionType::Absolute,
                    left: Val::Percent(50.0),
                    top: Val::Percent(50.0),
                    ..default()
                },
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

/// Update xypad visuals.
pub fn update_xypad_visuals(
    q_pad: Query<'_, '_, (&XyPadState, &Children)>,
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

#[inline]
const fn safe_inv_scale(computed: &ComputedNode) -> f32 {
    let inv = computed.inverse_scale_factor();
    if inv.is_finite() && inv > f32::EPSILON {
        inv
    } else {
        1.0
    }
}

fn node_logical_rect(ugt: &UiGlobalTransform, computed: &ComputedNode) -> Option<(Vec2, Vec2)> {
    let inv = safe_inv_scale(computed);
    let logical_size = computed.size() * inv;
    let logical_center = ugt.translation * inv;
    if !logical_size.is_finite()
        || !logical_center.is_finite()
        || logical_size.x <= f32::EPSILON
        || logical_size.y <= f32::EPSILON
    {
        return None;
    }
    Some((
        logical_center - logical_size * XYPAD_HALF_SCALE,
        logical_size,
    ))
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
    ),
>;

fn apply_xypad_touches(
    touches: &Touches,
    mut focus_manager: Option<&mut FocusManager>,
    pads: &mut XyPadControlQuery<'_, '_>,
    commands: &mut Commands<'_, '_>,
) {
    for (entity, mut state, bind, ugt_opt, computed_opt) in pads {
        let (Some(ugt), Some(computed)) = (ugt_opt, computed_opt) else {
            continue;
        };
        let Some((top_left, logical_size)) = node_logical_rect(ugt, computed) else {
            continue;
        };
        let matched = touches.iter().find(|touch| {
            point_in_rect(touch.position(), top_left, logical_size)
                || point_in_rect(touch.start_position(), top_left, logical_size)
        });
        if let Some(touch) = matched {
            let uv = ((touch.position() - top_left) / logical_size).clamp(Vec2::ZERO, Vec2::ONE);
            let (next_x, next_y) = (uv.x, (1.0 - uv.y).clamp(0.0, 1.0));
            if touches.just_pressed(touch.id())
                && let Some(fm) = focus_manager.as_deref_mut()
            {
                set_focus(fm, commands, entity);
            }
            if state.as_ref().x.to_bits() != next_x.to_bits()
                || state.as_ref().y.to_bits() != next_y.to_bits()
                || !state.as_ref().is_dragging
            {
                let s = state.as_mut();
                s.x = next_x;
                s.y = next_y;
                s.is_dragging = true;
            }
            if let Some(b) = bind {
                b.emit(commands, next_x, next_y);
            }
        } else if state.as_ref().is_dragging
            && (touches.any_just_released() || touches.any_just_canceled())
            && touches
                .iter_just_released()
                .chain(touches.iter_just_canceled())
                .any(|touch| {
                    point_in_rect(touch.position(), top_left, logical_size)
                        || point_in_rect(touch.start_position(), top_left, logical_size)
                })
        {
            state.is_dragging = false;
        }
    }
}

fn apply_xypad_keyboard(
    focused_ent: Entity,
    kb: &ButtonInput<KeyCode>,
    pads: &mut XyPadControlQuery<'_, '_>,
    commands: &mut Commands<'_, '_>,
) {
    let Ok((_, mut state, bind, _, _)) = pads.get_mut(focused_ent) else {
        return;
    };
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
        if let Some(b) = bind {
            b.emit(commands, x, y);
        }
    }
}

/// Handles multi-touch tracking and focused keyboard arrow/`Home` control for `XyPad` widgets.
/// Early-outs with zero churn when no touches or navigation keys are active.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn handle_xypad_touch_and_keyboard(
    touches: Option<Res<'_, Touches>>,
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
        apply_xypad_touches(t, focus_manager.as_deref_mut(), &mut pads, &mut commands);
    }

    if has_nav
        && let Some(focused_ent) = focused
        && let Some(kb) = keyboard.as_deref()
    {
        apply_xypad_keyboard(focused_ent, kb, &mut pads, &mut commands);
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
