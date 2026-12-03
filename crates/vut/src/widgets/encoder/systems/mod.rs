use bevy::prelude::*;

use super::{
    EncoderBindSignal, EncoderFill, EncoderMomentum, EncoderState, MAX_MOMENTUM_DT_SECS,
    apply_encoder_fill_rotation, encoder_angle, ordered_bounds, update_a11y_value_if_changed,
};
use crate::{Interaction, accessibility::A11yNode, signals::SignalCommandsExt};

const ENCODER_PRESSED_SCALE: f32 = 0.95;
const ENCODER_HOVERED_SCALE: f32 = 1.05;
const ENCODER_REST_SCALE: f32 = 1.0;
const ENCODER_ANIM_RATE: f32 = 15.0;
const ENCODER_SCALE_SNAP_EPSILON_SQ: f32 = 1e-6;

const ENCODER_MOMENTUM_MIN_VELOCITY: f32 = 0.005;
const ENCODER_VALUE_EPSILON: f32 = 1e-6;
const ENCODER_FRICTION_FREE: f32 = 0.92;
const ENCODER_FRICTION_AT_LIMIT: f32 = 0.75;
const REFERENCE_FRAME_RATE_HZ: f32 = 60.0;

#[inline]
const fn sanitize_momentum_dt(dt: f32) -> f32 {
    if dt.is_finite() {
        dt.clamp(0.0, MAX_MOMENTUM_DT_SECS)
    } else {
        0.0
    }
}

type EncoderAnimQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Interaction,
        &'static mut Transform,
        Option<&'static mut UiTransform>,
    ),
    With<EncoderState>,
>;

fn sync_encoder_ui_scale(ui_transform: &mut Option<Mut<'_, UiTransform>>, scale: f32) {
    let target = Vec2::splat(scale);
    if let Some(ui_ref) = ui_transform.as_deref()
        && ui_ref.scale != target
        && let Some(ui_mut) = ui_transform.as_deref_mut()
    {
        ui_mut.scale = target;
    }
}

/// Exponentially smooths encoder hover/press scale with bounded `dt`, snapping cleanly to target
/// and skipping `DerefMut` when converged for zero idle churn.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn update_encoder_animations(
    time: Res<'_, Time>,
    modality: Option<Res<'_, crate::touch::InputModality>>,
    mut query: EncoderAnimQuery<'_, '_>,
) {
    let safe_dt = sanitize_momentum_dt(time.delta_secs());
    let alpha = 1.0 - (-ENCODER_ANIM_RATE * safe_dt).exp();
    let suppress_hover = modality
        .as_deref()
        .copied()
        .is_some_and(crate::touch::InputModality::suppress_hover);

    for (interaction, mut transform, mut ui_transform) in &mut query {
        let target_scale = match interaction {
            Interaction::Pressed => ENCODER_PRESSED_SCALE,
            Interaction::Hovered if !suppress_hover => ENCODER_HOVERED_SCALE,
            Interaction::Hovered | Interaction::None => ENCODER_REST_SCALE,
        };
        let target_vec = Vec3::splat(target_scale);
        let current_scale = transform.as_ref().scale;

        if !current_scale.is_finite() {
            transform.scale = target_vec;
            sync_encoder_ui_scale(&mut ui_transform, target_scale);
            continue;
        }
        if current_scale == target_vec {
            sync_encoder_ui_scale(&mut ui_transform, target_scale);
            continue;
        }

        let dist_sq = (current_scale - target_vec).length_squared();
        if dist_sq <= ENCODER_SCALE_SNAP_EPSILON_SQ {
            transform.scale = target_vec;
            sync_encoder_ui_scale(&mut ui_transform, target_scale);
            continue;
        }
        if safe_dt <= 0.0 {
            continue;
        }

        let interpolated = current_scale.lerp(target_vec, alpha);
        let next_scale = if !interpolated.is_finite()
            || (interpolated - target_vec).length_squared() <= ENCODER_SCALE_SNAP_EPSILON_SQ
        {
            target_vec
        } else {
            interpolated
        };

        if next_scale != current_scale {
            transform.scale = next_scale;
        }
        sync_encoder_ui_scale(&mut ui_transform, next_scale.x);
    }
}

type EncoderMomentumQueryData<'a> = (
    &'a mut EncoderState,
    &'a mut EncoderMomentum,
    &'a Interaction,
    Option<&'a EncoderBindSignal>,
    Option<&'a Children>,
    Option<&'a crate::widgets::UserManipulating>,
    Option<&'a mut A11yNode>,
    Option<&'a crate::widgets::input_control::DirectNumericEntry>,
);

/// Applies bounded-`dt` kinetic momentum decay to rotary encoders after drag release, producing
/// zero component mutations when idle.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn update_encoder_momentum(
    time: Res<'_, Time>,
    mut query: Query<'_, '_, EncoderMomentumQueryData<'_>>,
    mut transforms: Query<'_, '_, (&mut Transform, Option<&mut UiTransform>), With<EncoderFill>>,
    mut commands: Commands<'_, '_>,
) {
    let safe_dt = sanitize_momentum_dt(time.delta_secs());

    for (
        mut state,
        mut momentum,
        interaction,
        bind_signal,
        children,
        user_manip,
        a11y_node,
        direct_entry,
    ) in &mut query
    {
        let (lo, hi) = ordered_bounds(state.as_ref().min, state.as_ref().max);
        let cur = state.as_ref().current;
        if !cur.is_finite() {
            state.current = lo;
            if momentum.as_ref().velocity != 0.0 || !momentum.as_ref().velocity.is_finite() {
                momentum.velocity = 0.0;
            }
            continue;
        }

        let vel = momentum.as_ref().velocity;
        if !vel.is_finite() {
            momentum.velocity = 0.0;
            continue;
        }

        if *interaction == Interaction::Pressed
            || user_manip.is_some()
            || direct_entry.is_some_and(|e| e.active)
        {
            continue;
        }

        if vel.abs() > ENCODER_MOMENTUM_MIN_VELOCITY {
            if safe_dt <= 0.0 {
                continue;
            }
            let value_change = vel * safe_dt;
            let new_val = cur + value_change;
            let clamped = new_val.clamp(lo, hi);

            if (cur - clamped).abs() > ENCODER_VALUE_EPSILON {
                state.current = clamped;
                update_a11y_value_if_changed(a11y_node, clamped);
                let angle = encoder_angle(clamped, lo, hi);
                if let Some(children) = children {
                    apply_encoder_fill_rotation(children, angle, &mut transforms);
                }
                if let Some(sig) = bind_signal {
                    commands.set_signal(sig.0, clamped);
                }

                let hit_limit = (new_val - clamped).abs() > ENCODER_VALUE_EPSILON;
                let friction = if hit_limit {
                    ENCODER_FRICTION_AT_LIMIT
                } else {
                    ENCODER_FRICTION_FREE
                };
                let decayed = vel * friction.powf(safe_dt * REFERENCE_FRAME_RATE_HZ);
                momentum.velocity = if decayed.is_finite() { decayed } else { 0.0 };
            } else {
                momentum.velocity = 0.0;
            }
        } else if vel != 0.0 {
            momentum.velocity = 0.0;
        }
    }
}

/// Syncs the visual rotation of `EncoderFill` to `EncoderState` whenever `EncoderState` changes.
pub fn sync_encoder_visual_rotation(
    query: Query<'_, '_, (&EncoderState, &Children), Changed<EncoderState>>,
    mut transforms: Query<'_, '_, (&mut Transform, Option<&mut UiTransform>), With<EncoderFill>>,
) {
    for (state, children) in &query {
        let angle = encoder_angle(state.current, state.min, state.max);
        apply_encoder_fill_rotation(children, angle, &mut transforms);
    }
}
