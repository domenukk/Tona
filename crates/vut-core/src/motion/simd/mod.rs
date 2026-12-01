//! 4-lane hardware SIMD analytical spring solvers (`glam::Vec4`: SSE2 / NEON / WASM `simd128`)
//! and perceptual `OKLab + alpha` color springs (`#![no_std]`-safe, `#![forbid(unsafe_code)]`).

use glam::Vec4;
use serde::{Deserialize, Serialize};

use super::{MotionPolicy, SETTLE_POS_EPS, SETTLE_VEL_EPS, SpringPropagator, SpringSpec};
use crate::color::{OklabColor, RgbaColor};

/// Sanitize a 4-lane `Vec4`, replacing any non-finite lane with the corresponding `fallback` lane.
#[inline]
fn sanitize_vec4(v: Vec4, fallback: Vec4) -> Vec4 {
    Vec4::select(v.is_finite_mask(), v, fallback)
}

/// 16-byte-aligned 4-lane SIMD damped-harmonic spring stepping four coupled channels
/// (e.g. `[tx, ty, sx, sy]` or `[oklab_l, oklab_a, oklab_b, alpha]`) in a single SIMD FMA pair.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpringVec4 {
    /// Current 4-lane simulated value.
    pub value: Vec4,
    /// Current 4-lane instantaneous velocity (units/sec).
    pub velocity: Vec4,
    /// Target 4-lane rest value.
    pub target: Vec4,
}

impl Default for SpringVec4 {
    fn default() -> Self {
        Self::settled(Vec4::ZERO)
    }
}

impl SpringVec4 {
    /// Initializes a settled 4-lane spring at `initial` (non-finite lanes clamp to `0.0`).
    #[inline]
    #[must_use]
    pub fn settled(initial: Vec4) -> Self {
        let clean = sanitize_vec4(initial, Vec4::ZERO);
        Self {
            value: clean,
            velocity: Vec4::ZERO,
            target: clean,
        }
    }

    /// Initializes a settled 4-lane spring from `[f32; 4]` (usable in `const` contexts).
    #[inline]
    #[must_use]
    pub const fn settled_array(initial: [f32; 4]) -> Self {
        let x = if initial[0].is_finite() {
            initial[0]
        } else {
            0.0
        };
        let y = if initial[1].is_finite() {
            initial[1]
        } else {
            0.0
        };
        let z = if initial[2].is_finite() {
            initial[2]
        } else {
            0.0
        };
        let w = if initial[3].is_finite() {
            initial[3]
        } else {
            0.0
        };
        let v = Vec4::from_array([x, y, z, w]);
        Self {
            value: v,
            velocity: Vec4::ZERO,
            target: v,
        }
    }

    /// Retargets all 4 lanes simultaneously while preserving instantaneous velocity.
    #[inline]
    pub fn retarget(&mut self, next_target: Vec4) {
        self.target = sanitize_vec4(next_target, self.target);
    }

    /// Retargets all 4 lanes from `[f32; 4]` while preserving instantaneous velocity.
    #[inline]
    pub fn retarget_array(&mut self, next_target: [f32; 4]) {
        self.retarget(Vec4::from_array(next_target));
    }

    /// Injects an additive 4-lane velocity impulse (e.g., gesture release velocity).
    #[inline]
    pub fn impulse(&mut self, delta_velocity: Vec4) {
        let clean = sanitize_vec4(delta_velocity, Vec4::ZERO);
        self.velocity += clean;
    }

    /// Snaps all 4 lanes directly to `next` and zeroes velocity (zero-animation jump).
    #[inline]
    pub fn snap(&mut self, next: Vec4) {
        let clean = sanitize_vec4(next, Vec4::ZERO);
        self.value = clean;
        self.target = clean;
        self.velocity = Vec4::ZERO;
    }

    /// O(1) exact settled check (zero velocity and bit-identical finite value == target).
    #[inline]
    #[must_use]
    pub fn is_exact_settled(&self) -> bool {
        self.velocity == Vec4::ZERO
            && self.value.to_array().map(f32::to_bits) == self.target.to_array().map(f32::to_bits)
            && self.value.is_finite()
    }

    /// Returns `true` when all 4 lanes are within position and velocity settle tolerances.
    #[inline]
    #[must_use]
    pub fn is_settled(&self) -> bool {
        let pos_ok = (self.value - self.target)
            .abs()
            .cmple(Vec4::splat(SETTLE_POS_EPS));
        let vel_ok = self.velocity.abs().cmple(Vec4::splat(SETTLE_VEL_EPS));
        (pos_ok & vel_ok).all()
    }

    /// Advances all 4 lanes simultaneously in hardware SIMD using a precomputed [`SpringPropagator`].
    ///
    /// Returns `true` when all 4 lanes have settled cleanly onto `self.target`.
    #[inline]
    pub fn step_with_propagator(&mut self, prop: SpringPropagator) -> bool {
        let target = sanitize_vec4(self.target, Vec4::ZERO);
        self.target = target;
        if self.is_exact_settled() {
            return true;
        }
        if !self.value.is_finite() || !self.velocity.is_finite() {
            self.value = target;
            self.velocity = Vec4::ZERO;
            return true;
        }
        let (m00, m01, m10, m11) = prop.coeffs();
        let x0 = self.value - target;
        let v0 = self.velocity;
        self.value = target + x0 * m00 + v0 * m01;
        self.velocity = x0 * m10 + v0 * m11;
        if self.is_settled() {
            self.value = target;
            self.velocity = Vec4::ZERO;
            true
        } else {
            false
        }
    }

    /// Advances all 4 lanes in hardware SIMD for `(dt_secs, spec, policy)`. Returns `true` if settled.
    #[inline]
    pub fn step(&mut self, dt_secs: f32, spec: SpringSpec, policy: MotionPolicy) -> bool {
        if matches!(policy, MotionPolicy::None) {
            let target = sanitize_vec4(self.target, Vec4::ZERO);
            self.target = target;
            self.value = target;
            self.velocity = Vec4::ZERO;
            return true;
        }
        if self.is_exact_settled() {
            return true;
        }
        let Some(prop) = spec.propagator(dt_secs, policy) else {
            return self.is_settled();
        };
        self.step_with_propagator(prop)
    }
}

/// Steps a contiguous slice of [`SpringVec4`] states with one shared [`SpringPropagator`],
/// returning the number of springs that remain active (not yet settled).
///
/// Shares a single trig/exponential solve across `4 * springs.len()` scalar channels while
/// keeping every iteration a tight branch-minimal 128-bit SIMD FMA update.
#[inline]
pub fn step_spring_vec4_batch(springs: &mut [SpringVec4], prop: SpringPropagator) -> usize {
    let mut active = 0usize;
    for sp in springs {
        if !sp.step_with_propagator(prop) {
            active += 1;
        }
    }
    active
}

/// Converts an sRGBA [`RgbaColor`] into a 4-lane perceptual `[L, a, b, alpha]` SIMD vector.
#[inline]
#[must_use]
pub fn rgba_to_oklaba_vec4(color: RgbaColor) -> Vec4 {
    let lab = color.to_oklab();
    Vec4::new(lab.l, lab.a, lab.b, lab.alpha.clamp(0.0, 1.0))
}

/// Converts a 4-lane perceptual `[L, a, b, alpha]` SIMD vector back to clamped sRGBA [`RgbaColor`].
#[inline]
#[must_use]
pub fn oklaba_vec4_to_rgba(v: Vec4) -> RgbaColor {
    OklabColor {
        l: v.x.clamp(0.0, 1.0),
        a: v.y.clamp(-0.5, 0.5),
        b: v.z.clamp(-0.5, 0.5),
        alpha: v.w.clamp(0.0, 1.0),
    }
    .to_rgba()
}

/// Perceptual `OKLab + alpha` color spring powered by 4-lane SIMD [`SpringVec4`].
///
/// Eliminates the muddy gray midpoints of sRGB channel interpolation while preserving velocity
/// across mid-flight hover/press/theme retargets.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpringOklaba {
    /// Underlying 4-lane `[L, a, b, alpha]` SIMD spring state.
    pub lanes: SpringVec4,
    /// Perceptual spring specification.
    pub spec: SpringSpec,
}

impl SpringOklaba {
    /// Creates a settled perceptual color spring starting at `initial` with `spec`.
    #[must_use]
    pub fn new(initial: RgbaColor, spec: SpringSpec) -> Self {
        Self {
            lanes: SpringVec4::settled(rgba_to_oklaba_vec4(initial)),
            spec,
        }
    }

    /// Retargets smoothly to `next` in perceptual `OKLab` space while keeping current velocity.
    #[inline]
    pub fn retarget(&mut self, next: RgbaColor) {
        self.lanes.retarget(rgba_to_oklaba_vec4(next));
    }

    /// Snaps immediately to `next` with zero velocity.
    #[inline]
    pub fn snap(&mut self, next: RgbaColor) {
        self.lanes.snap(rgba_to_oklaba_vec4(next));
    }

    /// Current interpolated sRGBA color.
    #[inline]
    #[must_use]
    pub fn current_rgba(&self) -> RgbaColor {
        oklaba_vec4_to_rgba(self.lanes.value)
    }

    /// Target sRGBA color.
    #[inline]
    #[must_use]
    pub fn target_rgba(&self) -> RgbaColor {
        oklaba_vec4_to_rgba(self.lanes.target)
    }

    /// Returns `true` when all 4 perceptual channels are settled.
    #[inline]
    #[must_use]
    pub fn is_settled(&self) -> bool {
        self.lanes.is_settled()
    }

    /// Returns `true` when all 4 perceptual channels match target bit-for-bit at zero velocity.
    #[inline]
    #[must_use]
    pub fn is_exact_settled(&self) -> bool {
        self.lanes.is_exact_settled()
    }

    /// Steps all 4 `[L, a, b, alpha]` channels with a precomputed [`SpringPropagator`].
    #[inline]
    pub fn step_with_propagator(&mut self, prop: SpringPropagator) -> bool {
        self.lanes.step_with_propagator(prop)
    }

    /// Steps all 4 `[L, a, b, alpha]` channels for `(dt_secs, policy)`.
    #[inline]
    pub fn step(&mut self, dt_secs: f32, policy: MotionPolicy) -> bool {
        self.lanes.step(dt_secs, self.spec, policy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simd_spring_vec4_matches_scalar_spring_to_fp_precision() {
        let spec = SpringSpec::BOUNCY;
        let mut simd = SpringVec4::settled(Vec4::new(0.0, -50.0, 1.0, 0.25));
        simd.retarget(Vec4::new(120.0, 40.0, 1.4, 1.0));
        simd.impulse(Vec4::new(25.0, -10.0, 0.2, 0.0));

        let mut s0 = super::super::SpringState {
            value: 0.0,
            velocity: 25.0,
            target: 120.0,
        };
        let mut s1 = super::super::SpringState {
            value: -50.0,
            velocity: -10.0,
            target: 40.0,
        };
        let mut s2 = super::super::SpringState {
            value: 1.0,
            velocity: 0.2,
            target: 1.4,
        };
        let mut s3 = super::super::SpringState {
            value: 0.25,
            velocity: 0.0,
            target: 1.0,
        };

        for _ in 0..90 {
            let dt = 1.0 / 60.0;
            let prop = spec
                .propagator(dt, MotionPolicy::Full)
                .expect("finite propagator");
            simd.step_with_propagator(prop);
            s0.step_with_propagator(prop);
            s1.step_with_propagator(prop);
            s2.step_with_propagator(prop);
            s3.step_with_propagator(prop);
            assert!((simd.value.x - s0.value).abs() < 1e-4);
            assert!((simd.value.y - s1.value).abs() < 1e-4);
            assert!((simd.value.z - s2.value).abs() < 1e-4);
            assert!((simd.value.w - s3.value).abs() < 1e-4);
        }
        assert!(simd.is_settled());
    }

    #[test]
    fn spring_oklaba_preserves_chroma_and_settles_exact() {
        let blue = RgbaColor::new(0.10, 0.42, 0.92, 1.0);
        let amber = RgbaColor::new(0.95, 0.68, 0.14, 1.0);
        let mut c = SpringOklaba::new(blue, SpringSpec::SMOOTH);
        c.retarget(amber);
        c.step(0.08, MotionPolicy::Full);
        let mid = c.current_rgba();
        assert!(mid.r > blue.r && mid.b < blue.b);
        for _ in 0..80 {
            c.step(1.0 / 60.0, MotionPolicy::Full);
        }
        assert!(c.is_settled());
        let end = c.current_rgba();
        assert!((end.r - amber.r).abs() < 2e-3);
        assert!((end.g - amber.g).abs() < 2e-3);
        assert!((end.b - amber.b).abs() < 2e-3);
    }
}
