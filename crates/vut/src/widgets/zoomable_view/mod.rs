use bevy::{ecs::relationship::Relationship, prelude::*};
use bevy_picking::prelude::PointerDrag;

use crate::{
    Interaction,
    environment::VutEnvironment,
    focus::{FocusManager, next_auto_tab_index},
    style::{HasModifier, Modifier},
    widget::{Widget, WidgetTuple},
};

const DEFAULT_ZOOM_SCALE: f32 = 1.0;
const DEFAULT_MIN_SCALE: f32 = 0.1;
const DEFAULT_MAX_SCALE: f32 = 10.0;
const PERCENT_FULL: f32 = 100.0;
const HALF_SCALE: f32 = 0.5;
const WHEEL_ZOOM_SPEED: f32 = 0.1;
const WHEEL_ZOOM_MIN_FACTOR: f32 = 0.1;
const WHEEL_PAN_STEP_PX: f32 = 10.0;
const KEYBOARD_ZOOM_IN_FACTOR: f32 = 1.15;
const KEYBOARD_ZOOM_OUT_FACTOR: f32 = 1.0 / KEYBOARD_ZOOM_IN_FACTOR;
const MIN_PINCH_DISTANCE_PX: f32 = 4.0;
const MIN_PINCH_RATIO: f32 = 0.25;
const MAX_PINCH_RATIO: f32 = 4.0;

#[derive(Component, Debug, Reflect)]
#[reflect(Component)]
/// State for a zoomable view.
pub struct ZoomState {
    /// Current scale factor.
    pub scale: f32,
    /// Current translation offset.
    pub offset: Vec2,
    /// Minimum allowed scale factor.
    pub min_scale: f32,
    /// Maximum allowed scale factor.
    pub max_scale: f32,
    /// Previous frame's distance between two active pinch fingers, if pinching.
    pub last_pinch_distance: Option<f32>,
    /// Previous frame's midpoint between two active pinch fingers, if pinching.
    pub last_pinch_midpoint: Option<Vec2>,
}

impl Default for ZoomState {
    fn default() -> Self {
        Self {
            scale: DEFAULT_ZOOM_SCALE,
            offset: Vec2::ZERO,
            min_scale: DEFAULT_MIN_SCALE,
            max_scale: DEFAULT_MAX_SCALE,
            last_pinch_distance: None,
            last_pinch_midpoint: None,
        }
    }
}

#[derive(Debug)]
/// A widget that allows zooming and panning its children.
pub struct ZoomableView<C: WidgetTuple = ()> {
    /// Modifier to apply to the container.
    pub modifier: Modifier,
    /// Children widgets to be zoomed and panned.
    pub children: C,
}

impl Default for ZoomableView<()> {
    fn default() -> Self {
        Self::new()
    }
}

impl ZoomableView<()> {
    /// Creates a new `ZoomableView` with default settings.
    #[must_use]
    pub fn new() -> Self {
        let modifier = Modifier::new()
            .overflow_clip()
            .width(Val::Percent(PERCENT_FULL))
            .height(Val::Percent(PERCENT_FULL));
        Self {
            modifier,
            children: (),
        }
    }
}

impl<C: WidgetTuple> ZoomableView<C> {
    /// Sets the children for this `ZoomableView`.
    #[must_use]
    pub fn children<C2: WidgetTuple>(self, children: C2) -> ZoomableView<C2> {
        ZoomableView {
            modifier: self.modifier,
            children,
        }
    }
}

impl<C: WidgetTuple> HasModifier for ZoomableView<C> {
    fn modifier_mut(&mut self) -> &mut Modifier {
        &mut self.modifier
    }
}

/// Component tagging the frame that contains the zoomable content.
#[derive(Component, Debug)]
pub struct ZoomContentFrame;

impl<C: WidgetTuple> Widget for ZoomableView<C> {
    fn spawn(self, parent: &mut ChildSpawnerCommands<'_>, env: &VutEnvironment) -> Entity {
        let mut cmd = parent.spawn((
            Node {
                overflow: Overflow::clip(),
                width: Val::Percent(PERCENT_FULL),
                height: Val::Percent(PERCENT_FULL),
                ..default()
            },
            Interaction::default(),
            ZoomState::default(),
            crate::accessibility::A11yNode::new(crate::accessibility::A11yRole::Group)
                .label("Zoomable View")
                .value("100%"),
            next_auto_tab_index(),
        ));

        self.modifier.apply(&mut cmd);
        let id = cmd.id();

        cmd.with_children(|b| {
            b.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    ..default()
                },
                UiTransform::IDENTITY,
                ZoomContentFrame,
            ))
            .with_children(|inner| {
                self.children.spawn_all(inner, env);
            });
        });

        cmd.commands().entity(id).observe(
            move |mut trigger: On<'_, '_, PointerPress>,
                  focus_manager: Option<ResMut<'_, FocusManager>>,
                  mut commands: Commands<'_, '_>| {
                trigger.propagate(false);
                if let Some(mut fm) = focus_manager {
                    crate::focus::set_focus_from_pointer(&mut fm, &mut commands, id);
                }
            },
        );

        // Add observer for panning via drag
        let id_clone = id;
        cmd.commands().entity(id).observe(
            move |mut trigger: On<'_, '_, PointerDrag>, mut q: Query<'_, '_, &mut ZoomState>| {
                trigger.propagate(false);
                if trigger.delta.is_finite()
                    && let Ok(mut state) = q.get_mut(id_clone)
                {
                    state.offset += trigger.delta;
                }
            },
        );

        id
    }
}

use crate::touch::{is_primary_shortcut_modifier, safe_inv_scale};

#[inline]
const fn ordered_scale_bounds(min_scale: f32, max_scale: f32) -> (f32, f32) {
    let lo = if min_scale.is_finite() && min_scale > f32::EPSILON {
        min_scale
    } else {
        DEFAULT_MIN_SCALE
    };
    let hi = if max_scale.is_finite() && max_scale > f32::EPSILON {
        max_scale
    } else {
        DEFAULT_MAX_SCALE
    };
    if lo <= hi { (lo, hi) } else { (hi, lo) }
}

fn midpoint_in_zoom_bounds(
    midpoint: Vec2,
    ugt_opt: Option<&UiGlobalTransform>,
    computed_opt: Option<&ComputedNode>,
) -> bool {
    let (Some(ugt), Some(computed)) = (ugt_opt, computed_opt) else {
        return true;
    };
    let inv = safe_inv_scale(computed);
    let logical_size = computed.size() * inv;
    if !logical_size.is_finite() || logical_size.x <= f32::EPSILON || logical_size.y <= f32::EPSILON
    {
        return true;
    }
    let logical_center = ugt.translation * inv;
    if !logical_center.is_finite() || !midpoint.is_finite() {
        return false;
    }
    let top_left = logical_center - logical_size * HALF_SCALE;
    let bottom_right = top_left + logical_size;
    midpoint.x >= top_left.x
        && midpoint.x <= bottom_right.x
        && midpoint.y >= top_left.y
        && midpoint.y <= bottom_right.y
}

fn apply_scale_multiplier(state: &mut Mut<'_, ZoomState>, factor: f32, pan_delta: Vec2) {
    if !factor.is_finite() || factor <= f32::EPSILON {
        return;
    }
    let (lo, hi) = ordered_scale_bounds(state.as_ref().min_scale, state.as_ref().max_scale);
    let old_scale = if state.as_ref().scale.is_finite() && state.as_ref().scale > f32::EPSILON {
        state.as_ref().scale
    } else {
        DEFAULT_ZOOM_SCALE
    };
    let next_scale = (old_scale * factor).clamp(lo, hi);
    let safe_pan = if pan_delta.is_finite() {
        pan_delta
    } else {
        Vec2::ZERO
    };
    let old_offset = if state.as_ref().offset.is_finite() {
        state.as_ref().offset
    } else {
        Vec2::ZERO
    };
    let next_offset = old_offset * (next_scale / old_scale) + safe_pan;
    if state.as_ref().scale.to_bits() != next_scale.to_bits()
        || state.as_ref().offset != next_offset
    {
        let s_mut = state.as_mut();
        s_mut.scale = next_scale;
        s_mut.offset = next_offset;
    }
}

type ZoomContainerQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut ZoomState,
        &'static Interaction,
        Option<&'static UiGlobalTransform>,
        Option<&'static ComputedNode>,
        Option<&'static Node>,
        Option<&'static InheritedVisibility>,
    ),
>;

type ZoomContentQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Transform,
        Option<&'static mut UiTransform>,
        &'static ChildOf,
    ),
    With<ZoomContentFrame>,
>;

type ZoomInputResources<'w> = (
    Option<Res<'w, ButtonInput<KeyCode>>>,
    Option<Res<'w, Touches>>,
    Option<Res<'w, FocusManager>>,
    Option<Res<'w, crate::touch::TouchGestureArena>>,
);

fn apply_zoom_pinch(
    pinch_pair: Option<(Vec2, Vec2)>,
    ugt_opt: Option<&UiGlobalTransform>,
    computed_opt: Option<&ComputedNode>,
    state: &mut Mut<'_, ZoomState>,
) {
    if let Some((p0, p1)) = pinch_pair {
        let midpoint = (p0 + p1) * HALF_SCALE;
        let distance = p0.distance(p1);
        let active_pinch = state.as_ref().last_pinch_distance.is_some();
        if distance >= MIN_PINCH_DISTANCE_PX
            && (active_pinch || midpoint_in_zoom_bounds(midpoint, ugt_opt, computed_opt))
        {
            if let (Some(prev_dist), Some(prev_mid)) = (
                state.as_ref().last_pinch_distance,
                state.as_ref().last_pinch_midpoint,
            ) && prev_dist >= MIN_PINCH_DISTANCE_PX
            {
                let ratio = (distance / prev_dist).clamp(MIN_PINCH_RATIO, MAX_PINCH_RATIO);
                let pan_delta = midpoint - prev_mid;
                apply_scale_multiplier(state, ratio, pan_delta);
            }
            if state.as_ref().last_pinch_distance != Some(distance)
                || state.as_ref().last_pinch_midpoint != Some(midpoint)
            {
                let s_mut = state.as_mut();
                s_mut.last_pinch_distance = Some(distance);
                s_mut.last_pinch_midpoint = Some(midpoint);
            }
        }
    } else if state.as_ref().last_pinch_distance.is_some()
        || state.as_ref().last_pinch_midpoint.is_some()
    {
        let s_mut = state.as_mut();
        s_mut.last_pinch_distance = None;
        s_mut.last_pinch_midpoint = None;
    }
}

fn apply_zoom_keyboard(kb: &ButtonInput<KeyCode>, state: &mut Mut<'_, ZoomState>) {
    if kb.just_pressed(KeyCode::Equal) || kb.just_pressed(KeyCode::NumpadAdd) {
        apply_scale_multiplier(state, KEYBOARD_ZOOM_IN_FACTOR, Vec2::ZERO);
    } else if kb.just_pressed(KeyCode::Minus) || kb.just_pressed(KeyCode::NumpadSubtract) {
        apply_scale_multiplier(state, KEYBOARD_ZOOM_OUT_FACTOR, Vec2::ZERO);
    } else if kb.just_pressed(KeyCode::Digit0) || kb.just_pressed(KeyCode::Numpad0) {
        let (lo, hi) = ordered_scale_bounds(state.as_ref().min_scale, state.as_ref().max_scale);
        let reset_scale = DEFAULT_ZOOM_SCALE.clamp(lo, hi);
        if state.as_ref().scale.to_bits() != reset_scale.to_bits()
            || state.as_ref().offset != Vec2::ZERO
        {
            let s_mut = state.as_mut();
            s_mut.scale = reset_scale;
            s_mut.offset = Vec2::ZERO;
        }
    }
}

fn sync_zoom_content_transforms(
    container_q: &ZoomContainerQuery<'_, '_>,
    content_q: &mut ZoomContentQuery<'_, '_>,
) {
    for (mut transform, ui_transform_opt, parent) in content_q {
        if let Ok((_, state, _, _, _, _, _)) = container_q.get(parent.get()) {
            let safe_x = if state.offset.x.is_finite() {
                state.offset.x
            } else {
                0.0
            };
            let safe_y = if state.offset.y.is_finite() {
                state.offset.y
            } else {
                0.0
            };
            let scale_scalar = if state.scale.is_finite() {
                state.scale
            } else {
                DEFAULT_ZOOM_SCALE
            };
            let safe_scale = Vec3::splat(scale_scalar);
            let tf_ref = transform.as_ref();
            if tf_ref.translation.x.to_bits() != safe_x.to_bits()
                || tf_ref.translation.y.to_bits() != safe_y.to_bits()
                || tf_ref.scale != safe_scale
            {
                let tf_mut = transform.as_mut();
                tf_mut.translation.x = safe_x;
                tf_mut.translation.y = safe_y;
                tf_mut.scale = safe_scale;
            }
            if let Some(mut ui_tf) = ui_transform_opt {
                let next_translation = Val2::px(safe_x, safe_y);
                let next_scale = Vec2::splat(scale_scalar);
                let ui_ref = ui_tf.as_ref();
                if ui_ref.translation != next_translation || ui_ref.scale != next_scale {
                    let ui_mut = ui_tf.as_mut();
                    ui_mut.translation = next_translation;
                    ui_mut.scale = next_scale;
                }
            }
        }
    }
}

fn unclaimed_pinch_pair(
    touches: &Touches,
    arena: Option<&crate::touch::TouchGestureArena>,
    entity: Entity,
) -> Option<((u64, u64), (Vec2, Vec2))> {
    let mut unclaimed = touches.iter().filter(|t| {
        t.position().is_finite()
            && !arena.is_some_and(|a| a.is_claimed_by_other(vut_core::PointerIdKey(t.id()), entity))
    });
    let first = unclaimed.next()?;
    let second = unclaimed.next()?;
    if unclaimed.next().is_some() {
        return None;
    }
    let (id0, id1) = if first.id() <= second.id() {
        (first.id(), second.id())
    } else {
        (second.id(), first.id())
    };
    Some(((id0, id1), (first.position(), second.position())))
}

/// Updates zoom and pan state from mouse wheel, 2-finger pinch/pan, and keyboard shortcuts.
///
/// Handles `=`/`-`/`0` when focused and syncs both `Transform` and `UiTransform` on
/// `ZoomContentFrame` with zero idle churn.
pub fn update_zoomable_physics(
    mut container_q: ZoomContainerQuery<'_, '_>,
    mut content_q: ZoomContentQuery<'_, '_>,
    mut scroll_evr: Option<MessageReader<'_, '_, bevy::input::mouse::MouseWheel>>,
    modality: Option<Res<'_, crate::touch::InputModality>>,
    mut active_pinch_ids: Local<'_, Vec<(Entity, u64, u64)>>,
    (keys, touches, focus_manager, arena): ZoomInputResources<'_>,
) {
    let mut wheel_y = 0.0;
    if let Some(ref mut reader) = scroll_evr {
        for ev in reader.read() {
            if ev.y.is_finite() {
                wheel_y += ev.y;
            }
        }
    }

    let is_ctrl = keys.as_deref().is_some_and(is_primary_shortcut_modifier);
    let focused_entity = focus_manager.as_deref().and_then(|fm| fm.focused_entity);
    let suppress_hover = modality
        .as_deref()
        .copied()
        .is_some_and(crate::touch::InputModality::suppress_hover);
    let has_two_plus_touches = touches.as_deref().is_some_and(|t| {
        let mut iter = t.iter();
        iter.next().is_some() && iter.next().is_some()
    });
    if !has_two_plus_touches && !active_pinch_ids.is_empty() {
        active_pinch_ids.clear();
    }

    for (entity, mut state, interaction, ugt_opt, computed_opt, node_opt, vis_opt) in
        &mut container_q
    {
        if !crate::touch::is_touch_visible(node_opt, vis_opt) {
            if !active_pinch_ids.is_empty() {
                active_pinch_ids.retain(|(e, _, _)| *e != entity);
            }
            if state.as_ref().last_pinch_distance.is_some()
                || state.as_ref().last_pinch_midpoint.is_some()
            {
                let s_mut = state.as_mut();
                s_mut.last_pinch_distance = None;
                s_mut.last_pinch_midpoint = None;
            }
            continue;
        }
        // 1. Mouse wheel zoom (Ctrl+wheel) or vertical pan when hovered (suppressed in touch mode)
        if !suppress_hover && *interaction == Interaction::Hovered && wheel_y != 0.0 {
            if is_ctrl {
                let factor = (1.0 + wheel_y * WHEEL_ZOOM_SPEED).max(WHEEL_ZOOM_MIN_FACTOR);
                apply_scale_multiplier(&mut state, factor, Vec2::ZERO);
            } else {
                let base_y = if state.as_ref().offset.y.is_finite() {
                    state.as_ref().offset.y
                } else {
                    0.0
                };
                state.offset.y = base_y + wheel_y * WHEEL_PAN_STEP_PX;
            }
        }

        // 2. 2-finger multiplicative pinch-to-zoom + centroid pan over unclaimed fingers (so a
        // third finger holding a slider/fader/joystick does not break pinch, and swapping fingers
        // resets baseline cleanly instead of jumping scale).
        let pinch_pair = if has_two_plus_touches {
            touches
                .as_deref()
                .and_then(|t| unclaimed_pinch_pair(t, arena.as_deref(), entity))
                .map(|((id0, id1), pts)| {
                    let pair_changed = active_pinch_ids
                        .iter()
                        .find(|(e, _, _)| *e == entity)
                        .is_some_and(|&(_, prev0, prev1)| prev0 != id0 || prev1 != id1);
                    if pair_changed {
                        let s_mut = state.as_mut();
                        s_mut.last_pinch_distance = None;
                        s_mut.last_pinch_midpoint = None;
                    }
                    if let Some(slot) = active_pinch_ids.iter_mut().find(|(e, _, _)| *e == entity) {
                        slot.1 = id0;
                        slot.2 = id1;
                    } else {
                        active_pinch_ids.push((entity, id0, id1));
                    }
                    pts
                })
        } else {
            None
        };
        if pinch_pair.is_none() && !active_pinch_ids.is_empty() {
            active_pinch_ids.retain(|(e, _, _)| *e != entity);
        }
        apply_zoom_pinch(pinch_pair, ugt_opt, computed_opt, &mut state);

        // 3. Keyboard zoom shortcuts when focused
        if focused_entity == Some(entity)
            && let Some(kb) = keys.as_deref()
        {
            apply_zoom_keyboard(kb, &mut state);
        }
    }

    sync_zoom_content_transforms(&container_q, &mut content_q);
}
