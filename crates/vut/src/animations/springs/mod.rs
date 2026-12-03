use bevy::prelude::*;

use crate::Interaction;

/// Maximum substep duration (seconds) used when integrating `InteractionSpring`.
pub(super) const MAX_SPRING_SUBSTEP_SECS: f32 = 0.016;
/// Maximum clamped frame delta (seconds) applied to `InteractionSpring` per update.
pub(super) const MAX_SPRING_DT_SECS: f32 = 0.25;

const SPRING_POS_EPSILON: f32 = 1e-4;
const SPRING_VEL_EPSILON: f32 = 1e-3;
const DEFAULT_HOVER_SCALE: f32 = 1.015;
const DEFAULT_PRESS_SCALE: f32 = 0.975;
const DEFAULT_PRESS_Y: f32 = 1.0;
const DEFAULT_SPRING_STIFFNESS: f32 = 360.0;
const DEFAULT_SPRING_DAMPING: f32 = 38.0;
const SUBTLE_HOVER_SCALE: f32 = 1.008;
const SUBTLE_PRESS_SCALE: f32 = 0.985;
const SUBTLE_PRESS_Y: f32 = 0.5;
const REST_SCALE: f32 = 1.0;
const REST_TRANSLATE_Y: f32 = 0.0;

/// Drives restrained, critically-damped hover/press feedback on `Interaction` changes.
///
/// Honors [`MotionSettings`](super::MotionSettings) (`Reduced` and `None` stay calm at rest).
#[derive(Component, Debug, Clone)]
pub struct InteractionSpring {
    /// Scale when hovered (default: `1.015`).
    pub hover_scale: f32,
    /// Scale when pressed (default: `0.975`).
    pub press_scale: f32,
    /// Y-offset when pressed in logical px (default: `1.0`).
    pub press_y: f32,
    /// Spring stiffness (default: `360.0`).
    pub stiffness: f32,
    /// Spring damping (default: `38.0`, critically damped).
    pub damping: f32,
    /// Current scale velocity.
    pub(crate) vel_scale: f32,
    /// Current Y-translation velocity.
    pub(crate) vel_y: f32,
}

impl Default for InteractionSpring {
    fn default() -> Self {
        Self {
            hover_scale: DEFAULT_HOVER_SCALE,
            press_scale: DEFAULT_PRESS_SCALE,
            press_y: DEFAULT_PRESS_Y,
            stiffness: DEFAULT_SPRING_STIFFNESS,
            damping: DEFAULT_SPRING_DAMPING,
            vel_scale: 0.0,
            vel_y: 0.0,
        }
    }
}

impl InteractionSpring {
    /// Creates a subtle spring suitable for small controls.
    #[must_use]
    pub const fn subtle() -> Self {
        Self {
            hover_scale: SUBTLE_HOVER_SCALE,
            press_scale: SUBTLE_PRESS_SCALE,
            press_y: SUBTLE_PRESS_Y,
            stiffness: DEFAULT_SPRING_STIFFNESS,
            damping: DEFAULT_SPRING_DAMPING,
            vel_scale: 0.0,
            vel_y: 0.0,
        }
    }
}

/// Integrates one spring axis with critically-damped backward-Euler substepping.
///
/// Guaranteed finite, monotone (no overshoot or ringing even on `dt = 0.08..0.5s`
/// spikes), and snaps to exact `(target, 0.0)` within convergence tolerance.
pub(super) fn step_spring_axis(
    value: f32,
    velocity: f32,
    target: f32,
    stiffness: f32,
    damping: f32,
    safe_dt: f32,
) -> (f32, f32) {
    if !value.is_finite() {
        return (target, 0.0);
    }
    let mut val = value;
    let mut vel = if velocity.is_finite() { velocity } else { 0.0 };

    if (val - target).abs() <= SPRING_POS_EPSILON && vel.abs() <= SPRING_VEL_EPSILON {
        return (target, 0.0);
    }

    let safe_k = if stiffness.is_finite() {
        stiffness.max(0.0)
    } else {
        DEFAULT_SPRING_STIFFNESS
    };
    let raw_c = if damping.is_finite() {
        damping.max(0.0)
    } else {
        DEFAULT_SPRING_DAMPING
    };

    if safe_k <= f32::EPSILON {
        return (target, 0.0);
    }

    let critical_damping = 2.0 * safe_k.sqrt();
    let effective_damping = raw_c.max(critical_damping);

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "substep count is clamped to 1.0..=u16::MAX"
    )]
    let steps = (safe_dt / MAX_SPRING_SUBSTEP_SECS)
        .ceil()
        .clamp(1.0, f32::from(u16::MAX)) as u16;
    let step_dt = safe_dt / f32::from(steps);
    let denom = 1.0 + effective_damping * step_dt + safe_k * step_dt * step_dt;

    for _ in 0..steps {
        let prev_disp = val - target;
        vel = (vel - step_dt * safe_k * prev_disp) / denom;
        val += step_dt * vel;
        let next_disp = val - target;
        // Guard any floating-point sign flip across target so critical/overdamped
        // integration never overshoots or rings.
        if (prev_disp > 0.0 && next_disp < 0.0) || (prev_disp < 0.0 && next_disp > 0.0) {
            val = target;
            vel = 0.0;
            break;
        }
    }

    if !val.is_finite()
        || !vel.is_finite()
        || ((val - target).abs() <= SPRING_POS_EPSILON && vel.abs() <= SPRING_VEL_EPSILON)
    {
        (target, 0.0)
    } else {
        (val, vel)
    }
}

#[inline]
const fn f32_bits_differ(a: f32, b: f32) -> bool {
    // Normalize -0.0 and +0.0 to equal so settled zero values never churn.
    let norm_a = if a == 0.0 { 0.0_f32 } else { a };
    let norm_b = if b == 0.0 { 0.0_f32 } else { b };
    norm_a.to_bits() != norm_b.to_bits()
}

type SpringQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Interaction,
        &'static mut InteractionSpring,
        Option<&'static mut Transform>,
        Option<&'static mut UiTransform>,
    ),
>;

fn is_interaction_spring_settled(
    spring_ref: &InteractionSpring,
    current: (f32, f32),
    target: (f32, f32),
    transform: Option<&Transform>,
    ui_transform: Option<&UiTransform>,
) -> bool {
    let (current_scale, current_y) = current;
    let (target_scale, target_y) = target;
    !f32_bits_differ(current_scale, target_scale)
        && spring_ref.vel_scale == 0.0
        && !f32_bits_differ(current_y, target_y)
        && spring_ref.vel_y == 0.0
        && transform.is_none_or(|tf| {
            !f32_bits_differ(tf.scale.y, target_scale) && !f32_bits_differ(tf.scale.z, target_scale)
        })
        && ui_transform.is_none_or(|ui| {
            !f32_bits_differ(ui.scale.x, target_scale)
                && !f32_bits_differ(ui.scale.y, target_scale)
                && match ui.translation.y {
                    Val::Px(v) => !f32_bits_differ(v, target_y),
                    Val::Percent(v) if v == 0.0 && target_y == 0.0 => true,
                    _ => false,
                }
        })
}

fn apply_spring_transforms(
    new_scale: f32,
    new_y: f32,
    transform: &mut Option<Mut<'_, Transform>>,
    ui_transform: &mut Option<Mut<'_, UiTransform>>,
) {
    if let Some(tf_ref) = transform.as_deref() {
        let new_scale_vec = Vec3::splat(new_scale);
        let scale_changed = f32_bits_differ(tf_ref.scale.x, new_scale_vec.x)
            || f32_bits_differ(tf_ref.scale.y, new_scale_vec.y)
            || f32_bits_differ(tf_ref.scale.z, new_scale_vec.z);
        let y_changed = f32_bits_differ(tf_ref.translation.y, new_y);
        if (scale_changed || y_changed)
            && let Some(tf_mut) = transform.as_deref_mut()
        {
            tf_mut.scale = new_scale_vec;
            tf_mut.translation.y = new_y;
        }
    }

    if let Some(ui_ref) = ui_transform.as_deref() {
        let new_ui_scale = Vec2::splat(new_scale);
        let new_ui_y = Val::Px(new_y);
        let ui_scale_changed = f32_bits_differ(ui_ref.scale.x, new_ui_scale.x)
            || f32_bits_differ(ui_ref.scale.y, new_ui_scale.y);
        let ui_y_changed = match ui_ref.translation.y {
            Val::Px(prev_y) => f32_bits_differ(prev_y, new_y),
            Val::Percent(v) if v == 0.0 && new_y == 0.0 => false,
            _ => new_y != 0.0,
        };
        if (ui_scale_changed || ui_y_changed)
            && let Some(ui_mut) = ui_transform.as_deref_mut()
        {
            ui_mut.scale = new_ui_scale;
            ui_mut.translation.y = new_ui_y;
        }
    }
}

/// Drives all [`InteractionSpring`] components in parallel across CPU cores (`par_iter_mut`).
///
/// Supports both Bevy `0.20` GPU `UiTransform` nodes and legacy `Transform` nodes while
/// bypassing all `DerefMut` writes once settled (zero static `Changed` ticks).
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub(super) fn update_interaction_springs(
    clock_override: Option<Res<'_, super::MotionClockOverride>>,
    time: Res<'_, Time>,
    motion: Option<Res<'_, super::MotionSettings>>,
    modality: Option<Res<'_, crate::touch::InputModality>>,
    mut query: SpringQuery<'_, '_>,
) {
    let raw_dt = clock_override
        .as_deref()
        .and_then(|c| c.fixed_dt_secs)
        .unwrap_or_else(|| time.delta_secs());
    if !raw_dt.is_finite() || raw_dt <= 0.0 {
        return;
    }
    let safe_dt = raw_dt.clamp(0.0, MAX_SPRING_DT_SECS);
    let suppress_spatial = motion
        .as_deref()
        .is_some_and(|m| !matches!(m.policy, vut_core::MotionPolicy::Full));
    let suppress_hover = modality.as_deref().is_some_and(|m| m.suppress_hover());

    query.par_iter_mut().for_each(
        |(interaction, mut spring, mut transform, mut ui_transform)| {
            let spring_ref = spring.as_ref();
            let (raw_target_scale, raw_target_y) = if suppress_spatial {
                (REST_SCALE, REST_TRANSLATE_Y)
            } else {
                match interaction {
                    Interaction::Pressed => (spring_ref.press_scale, spring_ref.press_y),
                    Interaction::Hovered if !suppress_hover => {
                        (spring_ref.hover_scale, REST_TRANSLATE_Y)
                    }
                    Interaction::Hovered | Interaction::None => (REST_SCALE, REST_TRANSLATE_Y),
                }
            };
            let target_scale = if raw_target_scale.is_finite() {
                raw_target_scale
            } else {
                REST_SCALE
            };
            let target_y = if raw_target_y.is_finite() {
                raw_target_y
            } else {
                REST_TRANSLATE_Y
            };

            let (current_scale, current_y) = if let Some(tf_ref) = transform.as_deref() {
                (tf_ref.scale.x, tf_ref.translation.y)
            } else if let Some(ui_ref) = ui_transform.as_deref() {
                let py = match ui_ref.translation.y {
                    Val::Px(v) => v,
                    _ => REST_TRANSLATE_Y,
                };
                (ui_ref.scale.x, py)
            } else {
                return;
            };
            let cur_vel_scale = spring_ref.vel_scale;
            let cur_vel_y = spring_ref.vel_y;

            if is_interaction_spring_settled(
                spring_ref,
                (current_scale, current_y),
                (target_scale, target_y),
                transform.as_deref(),
                ui_transform.as_deref(),
            ) {
                return;
            }

            let (new_scale, new_vel_scale) = step_spring_axis(
                current_scale,
                cur_vel_scale,
                target_scale,
                spring_ref.stiffness,
                spring_ref.damping,
                safe_dt,
            );
            let (new_y, new_vel_y) = step_spring_axis(
                current_y,
                cur_vel_y,
                target_y,
                spring_ref.stiffness,
                spring_ref.damping,
                safe_dt,
            );

            if f32_bits_differ(cur_vel_scale, new_vel_scale)
                || f32_bits_differ(cur_vel_y, new_vel_y)
            {
                spring.vel_scale = new_vel_scale;
                spring.vel_y = new_vel_y;
            }

            apply_spring_transforms(new_scale, new_y, &mut transform, &mut ui_transform);
        },
    );
}
