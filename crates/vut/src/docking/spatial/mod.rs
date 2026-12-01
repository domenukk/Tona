//! Optional 2.5D/3D floating window levitation, drag-velocity tilt, dynamic shadow depth lift,
//! and glass specular reflection steering.
//!
//! Strictly opt-in (`WindowSpatial3d` is never attached by default): windows without this
//! component incur zero CPU/GPU overhead, and `prefers-reduced-motion` (`MotionPolicy::Reduced` /
//! `None`) automatically settles floating windows flat at identity.

use bevy::prelude::*;
use vut_core::MotionPolicy;

use crate::animations::MotionSettings;

const MAX_DT_SECS: f32 = 0.05;
const TILT_DAMPING_RATE: f32 = 10.0;
const MIN_SHADOW_LIFT_BLUR_PX: f32 = 18.0;
const EXTRA_SHADOW_LIFT_BLUR_PX: f32 = 16.0;
const SHADOW_BASE_Y_OFFSET_PX: f32 = 10.0;
const SHADOW_EXTRA_Y_OFFSET_PX: f32 = 12.0;
const SHADOW_TILT_X_SHIFT_PX: f32 = 14.0;
const SHADOW_BASE_ALPHA: f32 = 0.28;
const SHADOW_EXTRA_ALPHA: f32 = 0.14;

/// Opt-in 2.5D/3D spatial motion component for floating `SubWindow`s or glass cards.
///
/// Animates gentle vertical levitation, micro-roll sway, drag-velocity tilt, dynamic `BoxShadow`
/// elevation lift, and (when paired with `GlassVibe`) tilts the live Fresnel specular reflection
/// vector across the glass shader.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[require(UiTransform)]
pub struct WindowSpatial3d {
    /// Master runtime toggle (`false` smoothly returns to identity).
    pub enabled: bool,
    /// Vertical levitation bob amplitude in logical pixels (`0.0` disables bobbing).
    pub float_amplitude_px: f32,
    /// Levitation cycle frequency in Hz (`0.35` = calm ~2.8 s float cycle).
    pub float_speed_hz: f32,
    /// Subtle roll angle sway in radians (`0.018` rad ≈ `1.0°`).
    pub sway_angle_rad: f32,
    /// Scale lift factor at peak levitation (`0.015` = `+1.5%` apparent proximity).
    pub lift_scale: f32,
    /// Velocity-reactive tilt gain when dragging the window horizontally/vertically.
    pub drag_tilt_strength: f32,
    /// When `true`, modulates `BoxShadow` offset & softness in sync with levitation & tilt.
    pub dynamic_shadow_lift: bool,
    /// Stagger phase offset in radians for multi-window spatial workspaces.
    pub phase_offset: f32,
    /// Current smoothed normalized tilt `(-1.0..=1.0)` (readable by shaders or custom widgets).
    pub current_tilt: Vec2,
    /// Current normalized elevation lift `0.0..=1.0`.
    pub current_lift: f32,
    elapsed_secs: f32,
    prev_layout_pos: Option<Vec2>,
}

impl Default for WindowSpatial3d {
    fn default() -> Self {
        Self::gentle_float()
    }
}

impl WindowSpatial3d {
    /// Calm ambient float (`3.5 px` vertical breathe, `0.45°` micro-sway, velocity drag tilt).
    #[must_use]
    pub const fn gentle_float() -> Self {
        Self {
            enabled: true,
            float_amplitude_px: 3.5,
            float_speed_hz: 0.28,
            sway_angle_rad: 0.008,
            lift_scale: 0.006,
            drag_tilt_strength: 0.010,
            dynamic_shadow_lift: true,
            phase_offset: 0.0,
            current_tilt: Vec2::ZERO,
            current_lift: 0.0,
            elapsed_secs: 0.0,
            prev_layout_pos: None,
        }
    }

    /// Showcase float (`6.0 px` bob, `0.8°` sway, restrained specular steering).
    #[must_use]
    pub const fn expressive_float() -> Self {
        Self {
            enabled: true,
            float_amplitude_px: 6.0,
            float_speed_hz: 0.34,
            sway_angle_rad: 0.014,
            lift_scale: 0.010,
            drag_tilt_strength: 0.014,
            dynamic_shadow_lift: true,
            phase_offset: 0.0,
            current_tilt: Vec2::ZERO,
            current_lift: 0.0,
            elapsed_secs: 0.0,
            prev_layout_pos: None,
        }
    }

    /// Drag-only velocity tilt (zero idle bobbing, 0 Hz battery friendly when stationary).
    #[must_use]
    pub const fn drag_tilt_only() -> Self {
        Self {
            enabled: true,
            float_amplitude_px: 0.0,
            float_speed_hz: 0.0,
            sway_angle_rad: 0.0,
            lift_scale: 0.0,
            drag_tilt_strength: 0.012,
            dynamic_shadow_lift: true,
            phase_offset: 0.0,
            current_tilt: Vec2::ZERO,
            current_lift: 0.0,
            elapsed_secs: 0.0,
            prev_layout_pos: None,
        }
    }

    /// Staggers the levitation phase in radians across sibling windows.
    #[must_use]
    pub const fn with_phase(mut self, phase_rad: f32) -> Self {
        self.phase_offset = phase_rad;
        self
    }

    /// Returns `true` when this window is actively animating (bobbing or settling tilt).
    #[must_use]
    pub fn is_animating(&self) -> bool {
        self.enabled
            && (self.float_amplitude_px > 1.0e-3
                || self.sway_angle_rad.abs() > 1.0e-4
                || self.current_tilt.length_squared() > 1.0e-5)
    }
}

#[cfg(feature = "glass")]
type SpatialWindowQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Node,
        &'static mut WindowSpatial3d,
        &'static mut UiTransform,
        Option<&'static mut BoxShadow>,
        Option<&'static mut crate::surfaces::GlassVibe>,
    ),
>;

#[cfg(not(feature = "glass"))]
type SpatialWindowQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Node,
        &'static mut WindowSpatial3d,
        &'static mut UiTransform,
        Option<&'static mut BoxShadow>,
    ),
>;

const fn node_px_pos(node: &Node) -> Option<Vec2> {
    if let (Val::Px(x), Val::Px(y)) = (node.left, node.top) {
        Some(Vec2::new(x, y))
    } else {
        None
    }
}

fn step_spatial_window(
    node: &Node,
    sp: &mut Mut<'_, WindowSpatial3d>,
    tf: &mut Mut<'_, UiTransform>,
    shadow_opt: Option<Mut<'_, BoxShadow>>,
    dt: f32,
    motion_allowed: bool,
) {
    let pos_now = node_px_pos(node);
    let sp_ref = sp.as_ref();
    if !sp_ref.enabled || !motion_allowed {
        if *tf.as_ref() != UiTransform::IDENTITY {
            **tf = UiTransform::IDENTITY;
        }
        if sp_ref.current_tilt != Vec2::ZERO
            || sp_ref.current_lift != 0.0
            || sp_ref.prev_layout_pos != pos_now
        {
            let sp_mut = sp.as_mut();
            sp_mut.current_tilt = Vec2::ZERO;
            sp_mut.current_lift = 0.0;
            sp_mut.prev_layout_pos = pos_now;
        }
        return;
    }

    let has_ambient = sp_ref.float_amplitude_px > 1.0e-3 || sp_ref.sway_angle_rad.abs() > 1.0e-4;
    let moved = pos_now != sp_ref.prev_layout_pos;
    // Fast idle early-exit: zero `Changed<WindowSpatial3d>` or `Changed<UiTransform>` churn when
    // settled with no ambient levitation and no layout motion.
    if !has_ambient && !moved && sp_ref.current_tilt == Vec2::ZERO && sp_ref.current_lift == 0.0 {
        if *tf.as_ref() != UiTransform::IDENTITY {
            **tf = UiTransform::IDENTITY;
        }
        return;
    }

    let next_elapsed = if has_ambient {
        (sp_ref.elapsed_secs + dt).rem_euclid(10_000.0)
    } else {
        sp_ref.elapsed_secs
    };

    // Measure drag velocity from layout left/top deltas for spring-damped inertial tilt.
    let mut target_tilt = Vec2::ZERO;
    if let (Some(cur), Some(prev)) = (pos_now, sp_ref.prev_layout_pos)
        && dt > 1.0e-5
    {
        let vel = (cur - prev) / dt;
        target_tilt.x = (vel.x * sp_ref.drag_tilt_strength * 0.025).clamp(-1.0, 1.0);
        target_tilt.y = (vel.y * sp_ref.drag_tilt_strength * 0.025).clamp(-1.0, 1.0);
    }

    let phase = next_elapsed * core::f32::consts::TAU * sp_ref.float_speed_hz + sp_ref.phase_offset;
    let bob_sin = if has_ambient { phase.sin() } else { 0.0 };
    let sway_cos = if has_ambient {
        (phase * 0.7 + 0.6).cos()
    } else {
        0.0
    };
    let lift_01 = if has_ambient {
        0.5 + 0.5 * bob_sin
    } else {
        sp_ref.current_tilt.length().clamp(0.0, 1.0)
    };

    if has_ambient {
        target_tilt.x = (target_tilt.x + sway_cos * 0.25).clamp(-1.0, 1.0);
        target_tilt.y = (target_tilt.y + bob_sin * 0.18).clamp(-1.0, 1.0);
    }

    let alpha = 1.0 - (-dt * TILT_DAMPING_RATE).exp();
    let lerped_tilt = sp_ref.current_tilt.lerp(target_tilt, alpha);
    let next_tilt = if lerped_tilt.length_squared() <= 1.0e-6 && target_tilt == Vec2::ZERO {
        Vec2::ZERO
    } else {
        lerped_tilt
    };
    let next_lift = if !has_ambient && next_tilt == Vec2::ZERO {
        0.0
    } else {
        lift_01
    };

    let dy = -bob_sin * sp_ref.float_amplitude_px;
    let dx = sway_cos * (sp_ref.float_amplitude_px * 0.28);
    let rot_rad = sway_cos * sp_ref.sway_angle_rad + next_tilt.x * 0.024;
    let scale_val = 1.0 + next_lift * sp_ref.lift_scale;
    let dynamic_shadow_lift = sp_ref.dynamic_shadow_lift;

    if next_elapsed.to_bits() != sp_ref.elapsed_secs.to_bits()
        || moved
        || next_tilt != sp_ref.current_tilt
        || next_lift.to_bits() != sp_ref.current_lift.to_bits()
    {
        let sp_mut = sp.as_mut();
        sp_mut.elapsed_secs = next_elapsed;
        sp_mut.prev_layout_pos = pos_now;
        sp_mut.current_tilt = next_tilt;
        sp_mut.current_lift = next_lift;
    }

    let next_tf = UiTransform {
        translation: Val2::px(dx, dy),
        scale: Vec2::splat(scale_val),
        rotation: Rot2::radians(rot_rad),
    };
    if *tf.as_ref() != next_tf {
        **tf = next_tf;
    }

    if dynamic_shadow_lift && let Some(mut shadow) = shadow_opt {
        let next_style = ShadowStyle {
            color: Color::srgba(
                0.0,
                0.02,
                0.06,
                SHADOW_BASE_ALPHA + next_lift * SHADOW_EXTRA_ALPHA,
            ),
            x_offset: Val::Px(-next_tilt.x * SHADOW_TILT_X_SHIFT_PX),
            y_offset: Val::Px(SHADOW_BASE_Y_OFFSET_PX + next_lift * SHADOW_EXTRA_Y_OFFSET_PX),
            spread_radius: Val::Px(0.0),
            blur_radius: Val::Px(MIN_SHADOW_LIFT_BLUR_PX + next_lift * EXTRA_SHADOW_LIFT_BLUR_PX),
        };
        let needs_write = shadow.as_ref().0.as_slice() != [next_style];
        if needs_write {
            shadow.0.clear();
            shadow.0.push(next_style);
        }
    }
}

/// Updates opt-in [`WindowSpatial3d`] floating windows, dynamic shadow elevation, and live
/// `GlassVibe` specular reflection tilt.
#[expect(
    clippy::needless_pass_by_value,
    reason = "Bevy SystemParam requires pass-by-value"
)]
pub fn update_window_spatial_3d(
    time: Option<Res<'_, Time>>,
    motion: Option<Res<'_, MotionSettings>>,
    mut query: SpatialWindowQuery<'_, '_>,
) {
    let dt = time
        .as_deref()
        .map_or(0.0, |t| t.delta_secs().clamp(0.0, MAX_DT_SECS));
    let motion_allowed = motion
        .as_deref()
        .is_none_or(|m| m.policy == MotionPolicy::Full);

    #[cfg(feature = "glass")]
    for (node, mut sp, mut tf, shadow_opt, vibe_opt) in &mut query {
        step_spatial_window(node, &mut sp, &mut tf, shadow_opt, dt, motion_allowed);
        let sp_ref = sp.as_ref();
        if let Some(mut vibe) = vibe_opt {
            if (vibe.as_ref().tilt - sp_ref.current_tilt).length_squared() > 1.0e-6 {
                vibe.tilt = sp_ref.current_tilt;
            }
            if (vibe.as_ref().lift - sp_ref.current_lift).abs() > 1.0e-4 {
                vibe.lift = sp_ref.current_lift;
            }
        }
    }

    #[cfg(not(feature = "glass"))]
    for (node, mut sp, mut tf, shadow_opt) in &mut query {
        step_spatial_window(node, &mut sp, &mut tf, shadow_opt, dt, motion_allowed);
    }
}

#[cfg(test)]
mod tests {
    use core::time::Duration;

    use super::*;

    #[test]
    fn spatial_window_floats_and_obeys_reduced_motion() {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<MotionSettings>()
            .add_systems(Update, update_window_spatial_3d);

        let win = app
            .world_mut()
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(100.0),
                    top: Val::Px(100.0),
                    ..default()
                },
                WindowSpatial3d::expressive_float(),
            ))
            .id();

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(32));
        app.update();

        let Some(tf) = app.world().get::<UiTransform>(win) else {
            panic!("UiTransform missing");
        };
        assert_ne!(*tf, UiTransform::IDENTITY);

        // Switching to reduced motion immediately flattens the floating window.
        app.world_mut().resource_mut::<MotionSettings>().policy = MotionPolicy::Reduced;
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(16));
        app.update();
        assert_eq!(
            app.world().get::<UiTransform>(win),
            Some(&UiTransform::IDENTITY)
        );
    }
}
