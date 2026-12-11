//! Pointer press/drag, state-persistence, and two-way signal observers for [`super::Slider`].

use bevy::{
    prelude::*,
    ui::{ComputedNode, RelativeCursorPosition, UiGlobalTransform},
};
use bevy_picking::pointer::PointerId;

use super::{
    SHIFT_KEYS, SLIDER_DEFAULT_H_WIDTH_PX, SLIDER_DOUBLE_TAP_SECS, SLIDER_FINE_DRAG_SCALE,
    SLIDER_VALUE_EPSILON, SliderBindSignal, SliderMutQuery, SliderOrientation, SliderPressQuery,
    SliderState, SliderTrack, commit_slider_value, crossed_bipolar_origin, ordered_bounds, systems,
};
use crate::{
    accessibility::A11yNode,
    focus::{FocusManager, OnBlur, set_focus_from_pointer},
    persistence::{PushStateKey, SerializedValue},
    signals::{OnChange, SignalCommandsExt},
    widgets::{UserManipulating, input_control::DirectNumericEntry},
};

fn attach_slider_track_press_observer(
    cmd: &mut EntityCommands<'_>,
    slider_entity: Entity,
    track_entity: Entity,
) {
    cmd.commands().entity(track_entity).observe(
        move |mut trigger: On<'_, '_, PointerPress>,
              time: Option<Res<'_, Time>>,
              track_q: Query<'_, '_, &RelativeCursorPosition, With<SliderTrack>>,
              mut slider_q: SliderPressQuery<'_, '_>,
              focus_manager: Option<ResMut<'_, FocusManager>>,
              mut haptics: Option<MessageWriter<'_, crate::touch::HapticRequest>>,
              mut commands: Commands<'_, '_>| {
            if trigger.button != PointerButton::Primary {
                return;
            }
            trigger.propagate(false);
            // Touch presses defer to `handle_slider_touch_capture` + `TouchGestureArena` so vertical
            // panel scrolling over a horizontal slider never scrambles its value on finger down.
            if matches!(trigger.pointer.id, PointerId::Touch(_)) {
                return;
            }
            if let Some(mut fm) = focus_manager {
                set_focus_from_pointer(&mut fm, &mut commands, slider_entity);
            }
            let Ok((mut state, mut tap, mut a11y, bind, key)) = slider_q.get_mut(slider_entity)
            else {
                return;
            };
            if let Some(now) = time
                .as_deref()
                .map(Time::elapsed_secs)
                .filter(|t| t.is_finite())
            {
                if tap.as_ref().last_secs.is_some_and(|prev| {
                    (now - prev) >= 0.0 && (now - prev) < SLIDER_DOUBLE_TAP_SECS
                }) {
                    tap.last_secs = None;
                    let reset = state.as_ref().default_value;
                    if commit_slider_value(
                        slider_entity,
                        reset,
                        &mut state,
                        a11y.as_mut(),
                        bind,
                        key,
                        &mut commands,
                    ) && let Some(ref mut hw) = haptics
                    {
                        hw.write(crate::touch::HapticRequest(
                            vut_core::HapticEvent::DetentSnap,
                        ));
                    }
                    return;
                }
                tap.last_secs = Some(now);
            }

            // Bevy 0.20 RelativeCursorPosition::normalized is center-origin [-0.5, +0.5].
            if let Ok(rcp) = track_q.get(track_entity)
                && let Some(norm_centered) = rcp.normalized
                && norm_centered.x.is_finite()
                && norm_centered.y.is_finite()
            {
                let uv = (norm_centered + Vec2::splat(0.5)).clamp(Vec2::ZERO, Vec2::ONE);
                let frac = match state.as_ref().orientation {
                    SliderOrientation::Horizontal => uv.x,
                    SliderOrientation::Vertical => 1.0 - uv.y,
                };
                let (lo, hi) = ordered_bounds(state.as_ref().min, state.as_ref().max);
                let prev = state.as_ref().current;
                let target = lo + frac * (hi - lo);
                if commit_slider_value(
                    slider_entity,
                    target,
                    &mut state,
                    a11y.as_mut(),
                    bind,
                    key,
                    &mut commands,
                ) && crossed_bipolar_origin(state.as_ref(), prev, state.as_ref().current)
                    && let Some(ref mut hw) = haptics
                {
                    hw.write(crate::touch::HapticRequest(
                        vut_core::HapticEvent::DetentSnap,
                    ));
                }
            }
        },
    );
}

fn attach_slider_track_drag_observers(
    cmd: &mut EntityCommands<'_>,
    slider_entity: Entity,
    track_entity: Entity,
) {
    cmd.commands().entity(track_entity).observe(
        move |mut trigger: On<'_, '_, PointerDragStart>, mut commands: Commands<'_, '_>| {
            if matches!(trigger.pointer.id, PointerId::Touch(_)) {
                return;
            }
            trigger.propagate(false);
            commands.entity(slider_entity).try_insert(UserManipulating);
        },
    );

    cmd.commands().entity(track_entity).observe(
        move |mut trigger: On<'_, '_, PointerDragEnd>, mut commands: Commands<'_, '_>| {
            if matches!(trigger.pointer.id, PointerId::Touch(_)) {
                return;
            }
            trigger.propagate(false);
            commands
                .entity(slider_entity)
                .try_remove::<UserManipulating>();
        },
    );

    cmd.commands().entity(track_entity).observe(
        move |mut trigger: On<'_, '_, PointerDrag>,
              keyboard: Option<Res<'_, ButtonInput<KeyCode>>>,
              ui_scale: Option<Res<'_, UiScale>>,
              track_q: Query<
            '_,
            '_,
            (&ComputedNode, Option<&UiGlobalTransform>),
            With<SliderTrack>,
        >,
              mut slider_q: SliderMutQuery<'_, '_>,
              mut haptics: Option<MessageWriter<'_, crate::touch::HapticRequest>>,
              mut commands: Commands<'_, '_>| {
            if matches!(trigger.pointer.id, PointerId::Touch(_)) {
                return;
            }
            trigger.propagate(false);
            let Ok((mut state, mut a11y, bind, key)) = slider_q.get_mut(slider_entity) else {
                return;
            };
            let us = crate::touch::sanitize_ui_scale(ui_scale.as_deref());
            let span_px = match track_q.get(track_entity) {
                Ok((comp, ugt_opt)) => {
                    let inv = comp.inverse_scale_factor();
                    let safe_inv = if inv.is_finite() && inv > f32::EPSILON {
                        inv
                    } else {
                        1.0
                    };
                    let eff_phys = ugt_opt.map_or_else(
                        || comp.size(),
                        |ugt| crate::touch::ui_transform_aabb_size(comp.size(), ugt),
                    );
                    let axis_px = match state.as_ref().orientation {
                        SliderOrientation::Horizontal => eff_phys.x,
                        SliderOrientation::Vertical => eff_phys.y,
                    } * safe_inv
                        * us;
                    if axis_px.is_finite() && axis_px > 4.0 {
                        axis_px
                    } else {
                        SLIDER_DEFAULT_H_WIDTH_PX * us
                    }
                }
                Err(err) => {
                    tracing::trace!("Slider track {track_entity:?} ComputedNode fallback: {err}");
                    SLIDER_DEFAULT_H_WIDTH_PX * us
                }
            };
            let axis_delta = match state.as_ref().orientation {
                SliderOrientation::Horizontal => trigger.delta.x,
                SliderOrientation::Vertical => -trigger.delta.y,
            };
            if !axis_delta.is_finite() {
                return;
            }
            let fine = keyboard
                .as_deref()
                .is_some_and(|kb| kb.any_pressed(SHIFT_KEYS));
            let scale = if fine { SLIDER_FINE_DRAG_SCALE } else { 1.0 };
            let (lo, hi) = ordered_bounds(state.as_ref().min, state.as_ref().max);
            let prev = state.as_ref().current;
            let next = prev + (axis_delta / span_px) * (hi - lo) * scale;
            if commit_slider_value(
                slider_entity,
                next,
                &mut state,
                a11y.as_mut(),
                bind,
                key,
                &mut commands,
            ) && crossed_bipolar_origin(state.as_ref(), prev, state.as_ref().current)
                && let Some(ref mut hw) = haptics
            {
                hw.write(crate::touch::HapticRequest(
                    vut_core::HapticEvent::DetentSnap,
                ));
            }
        },
    );
}

fn attach_slider_state_and_signal_observers(
    cmd: &mut EntityCommands<'_>,
    slider_entity: Entity,
    bind_signal: Option<Entity>,
    state_key: Option<String>,
) {
    if let Some(key) = state_key {
        cmd.observe(
            move |trigger: On<'_, '_, PushStateKey>,
                  mut query: Query<
                '_,
                '_,
                (
                    &mut SliderState,
                    Option<&mut A11yNode>,
                    Option<&SliderBindSignal>,
                ),
            >,
                  mut commands: Commands<'_, '_>| {
                if trigger.key != key {
                    return;
                }
                if let SerializedValue::Float(val) = trigger.value
                    && let Ok((mut state, mut a11y, bind)) = query.get_mut(slider_entity)
                {
                    commit_slider_value(
                        slider_entity,
                        val,
                        &mut state,
                        a11y.as_mut(),
                        bind,
                        None,
                        &mut commands,
                    );
                }
            },
        );
    }

    if let Some(sig) = bind_signal {
        cmd.commands().observe_signal_scoped(
            sig,
            slider_entity,
            move |trigger: On<'_, '_, OnChange<f32>>,
                  mut query: Query<'_, '_, (&mut SliderState, Option<&mut A11yNode>)>| {
                if !trigger.new_value.is_finite() {
                    return;
                }
                if let Ok((mut state, a11y)) = query.get_mut(slider_entity) {
                    let (lo, hi) = ordered_bounds(state.as_ref().min, state.as_ref().max);
                    let clamped = trigger.new_value.clamp(lo, hi) + 0.0;
                    if (state.as_ref().current - clamped).abs() > SLIDER_VALUE_EPSILON {
                        state.current = clamped;
                        if let Some(mut node) = a11y {
                            systems::sync_slider_a11y(state.as_ref(), &mut node, None);
                        }
                    }
                }
            },
        );
    }
}

pub(super) fn attach_slider_observers(
    cmd: &mut EntityCommands<'_>,
    slider_entity: Entity,
    track_entity: Entity,
    bind_signal: Option<Entity>,
    state_key: Option<String>,
) {
    attach_slider_track_press_observer(cmd, slider_entity, track_entity);
    attach_slider_track_drag_observers(cmd, slider_entity, track_entity);

    cmd.observe(
        move |mut trigger: On<'_, '_, PointerPress>,
              focus_manager: Option<ResMut<'_, FocusManager>>,
              mut commands: Commands<'_, '_>| {
            trigger.propagate(false);
            if let Some(mut fm) = focus_manager {
                set_focus_from_pointer(&mut fm, &mut commands, slider_entity);
            }
        },
    );

    cmd.observe(
        move |_: On<'_, '_, OnBlur>, mut entries: Query<'_, '_, &mut DirectNumericEntry>| {
            if let Ok(mut entry) = entries.get_mut(slider_entity)
                && entry.as_ref().active
            {
                entry.active = false;
                entry.buffer.clear();
            }
        },
    );

    attach_slider_state_and_signal_observers(cmd, slider_entity, bind_signal, state_key);
}
