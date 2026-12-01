//! Analytical springs, 4-lane SIMD solvers, easing curves, presets, keyframes, and FLIP deltas.

pub mod presets;
pub mod simd;

pub use glam::Vec4 as SimdVec4;
pub use presets::{
    KeyframeClip, KeyframePlayback, MotionPose, MotionPreset, OpacityEnvelope, PoseKeyframe,
};
use serde::{Deserialize, Serialize};
pub use simd::{
    SpringOklaba, SpringVec4, oklaba_vec4_to_rgba, rgba_to_oklaba_vec4, step_spring_vec4_batch,
};

const MIN_RESPONSE_SECS: f32 = 0.02;
const MIN_DAMPING_RATIO: f32 = 0.05;
const MAX_STEP_DT_SECS: f32 = 0.1;
const SETTLE_POS_EPS: f32 = 1e-4;
const SETTLE_VEL_EPS: f32 = 1e-3;
const LOG2_E: f32 = core::f32::consts::LOG2_E;
const LN_2: f32 = core::f32::consts::LN_2;

#[inline]
fn fast_sqrtf(x: f32) -> f32 {
    #[cfg(feature = "std")]
    {
        x.sqrt()
    }
    #[cfg(not(feature = "std"))]
    {
        libm::sqrtf(x)
    }
}

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "Exponent range is clamped to [-126, 127], exact in i32 and f32"
)]
fn fast_exp2f(z: f32) -> f32 {
    if !z.is_finite() {
        return if z.is_nan() || z < 0.0 {
            0.0
        } else {
            f32::INFINITY
        };
    }
    if z <= -126.0 {
        return 0.0;
    }
    if z >= 127.0 {
        return f32::INFINITY;
    }
    let kf = if z >= 0.0 { z + 0.5 } else { z - 0.5 };
    let k = kf as i32;
    let r = z - (k as f32);
    let t = r * LN_2;
    let poly = 1.0
        + t * (1.0
            + t * (0.5
                + t * ((1.0 / 6.0)
                    + t * ((1.0 / 24.0) + t * ((1.0 / 120.0) + t * (1.0 / 720.0))))));
    let scale = f32::from_bits((k + 127).cast_unsigned() << 23);
    poly * scale
}

#[inline]
fn fast_expf(x: f32) -> f32 {
    fast_exp2f(x * LOG2_E)
}

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "Quadrant index |rad| <= 1e5 fits cleanly in i32 and f32 mantissa"
)]
fn fast_sincosf(rad: f32) -> (f32, f32) {
    const PI_OVER_2_HI: f32 = core::f32::consts::FRAC_PI_2;
    const PI_OVER_2_LO: f32 = (core::f64::consts::FRAC_PI_2 - (PI_OVER_2_HI as f64)) as f32;
    if !rad.is_finite() {
        return (0.0, 1.0);
    }
    if rad.abs() > 1.0e5 {
        return (libm::sinf(rad), libm::cosf(rad));
    }
    let qf = rad * core::f32::consts::FRAC_2_PI;
    let k = (if qf >= 0.0 { qf + 0.5 } else { qf - 0.5 }) as i32;
    let kf = k as f32;
    let r = (rad - kf * PI_OVER_2_HI) - kf * PI_OVER_2_LO;
    let r2 = r * r;
    let s = r * (1.0 + r2 * (-1.666_666_7e-1 + r2 * (8.333_332e-3 + r2 * (-1.984_09e-4))));
    let c =
        1.0 + r2 * (-0.5 + r2 * (4.166_664_6e-2 + r2 * (-1.388_731_6e-3 + r2 * 2.443_315_7e-5)));
    match k & 3 {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

/// Global accessibility motion policy (maps directly to OS/Web `prefers-reduced-motion`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MotionPolicy {
    /// Full physical springs, spatial slides, FLIP layout glides, and subtle micro-motion.
    #[default]
    Full,
    /// Replaces spatial slides/scales/bounces with calm `<= 120 ms` opacity crossfades.
    Reduced,
    /// Snaps all transitions instantaneously without temporal animation.
    None,
}

/// Perceptual damped-harmonic spring specification (response time + damping ratio).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpringSpec {
    /// Approximate settle response period in seconds (`0.15` snappy .. `0.55` gentle).
    pub response_secs: f32,
    /// Damping ratio (`1.0` critically damped, `< 1.0` lively bounce, `> 1.0` overdamped).
    pub damping_ratio: f32,
}

impl Default for SpringSpec {
    fn default() -> Self {
        Self::SMOOTH
    }
}

impl SpringSpec {
    /// Creates a custom spring specification with perceptual `response_secs` and `damping_ratio`.
    #[must_use]
    pub const fn new(response_secs: f32, damping_ratio: f32) -> Self {
        Self {
            response_secs,
            damping_ratio,
        }
    }

    /// Crisp, responsive button/chip/toggle spring (`0.16 s`, damping `0.94`).
    pub const SNAPPY: Self = Self {
        response_secs: 0.16,
        damping_ratio: 0.94,
    };
    /// Critically damped smooth panel/tab/indicator spring (`0.25 s`, damping `1.0`).
    pub const SMOOTH: Self = Self {
        response_secs: 0.25,
        damping_ratio: 1.0,
    };
    /// Gentle modal/sheet/drawer spatial transition (`0.34 s`, damping `0.98`).
    pub const GENTLE: Self = Self {
        response_secs: 0.34,
        damping_ratio: 0.98,
    };
    /// Expressive subtly underdamped spring (`0.30 s`, damping `0.78`, restrained ~2% settle).
    pub const BOUNCY: Self = Self {
        response_secs: 0.30,
        damping_ratio: 0.78,
    };

    /// Angular natural frequency `w0 = 2 * pi / response_secs`.
    #[must_use]
    pub const fn angular_frequency(self) -> f32 {
        let r = if self.response_secs.is_finite() && self.response_secs > MIN_RESPONSE_SECS {
            self.response_secs
        } else {
            MIN_RESPONSE_SECS
        };
        core::f32::consts::TAU / r
    }

    /// Clamped positive damping ratio.
    #[must_use]
    pub const fn safe_damping(self) -> f32 {
        if self.damping_ratio.is_finite() && self.damping_ratio > MIN_DAMPING_RATIO {
            self.damping_ratio
        } else {
            MIN_DAMPING_RATIO
        }
    }

    /// Precomputes the closed-form 2x2 harmonic state-transition matrix for `(dt_secs, policy)`
    /// so multi-axis springs (`SpringTransform`) share one trig/exponential solve across all axes.
    #[inline]
    #[must_use]
    pub fn propagator(self, dt_secs: f32, policy: MotionPolicy) -> Option<SpringPropagator> {
        if matches!(policy, MotionPolicy::None) {
            return Some(SpringPropagator::SNAP);
        }
        if !dt_secs.is_finite() || dt_secs <= 0.0 {
            return None;
        }
        let dt = dt_secs.min(MAX_STEP_DT_SECS);
        let effective = match policy {
            MotionPolicy::Full => self,
            MotionPolicy::Reduced | MotionPolicy::None => Self {
                response_secs: self.response_secs.min(0.12),
                damping_ratio: 1.0,
            },
        };
        let w = effective.angular_frequency();
        let z = effective.safe_damping();

        if z < 1.0 - 1e-4 {
            let wd = w * fast_sqrtf(1.0 - z * z);
            let zw = z * w;
            let decay = fast_expf(-zw * dt);
            let (sin_t, cos_t) = fast_sincosf(wd * dt);
            let inv_wd = 1.0 / wd;
            let zw_over_wd = zw * inv_wd;
            Some(SpringPropagator {
                m00: decay * (cos_t + zw_over_wd * sin_t),
                m01: decay * (sin_t * inv_wd),
                m10: -decay * (w * w * inv_wd) * sin_t,
                m11: decay * (cos_t - zw_over_wd * sin_t),
            })
        } else if z > 1.0 + 1e-4 {
            let root = w * fast_sqrtf(z * z - 1.0);
            let r1 = -w * z + root;
            let r2 = -w * z - root;
            let inv_span = 1.0 / (r1 - r2);
            let e1 = fast_expf(r1 * dt);
            let e2 = fast_expf(r2 * dt);
            let m00 = (r1 * e2 - r2 * e1) * inv_span;
            let m01 = (e1 - e2) * inv_span;
            let m10 = r1 * r2 * (e2 - e1) * inv_span;
            let m11 = (r1 * e1 - r2 * e2) * inv_span;
            Some(SpringPropagator { m00, m01, m10, m11 })
        } else {
            let decay = fast_expf(-w * dt);
            let wdt = w * dt;
            Some(SpringPropagator {
                m00: decay * (1.0 + wdt),
                m01: decay * dt,
                m10: -decay * (w * wdt),
                m11: decay * (1.0 - wdt),
            })
        }
    }
}

/// Precomputed 2x2 closed-form harmonic state-transition matrix `(x, v)' = M * (x0, v0)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringPropagator {
    m00: f32,
    m01: f32,
    m10: f32,
    m11: f32,
}

impl SpringPropagator {
    const SNAP: Self = Self {
        m00: 0.0,
        m01: 0.0,
        m10: 0.0,
        m11: 0.0,
    };

    /// Returns the 2x2 closed-form state-transition coefficients `(m00, m01, m10, m11)`.
    #[inline]
    #[must_use]
    pub const fn coeffs(self) -> (f32, f32, f32, f32) {
        (self.m00, self.m01, self.m10, self.m11)
    }
}

/// Velocity-preserving scalar damped-harmonic spring state.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpringState {
    /// Current simulated value.
    pub value: f32,
    /// Current instantaneous velocity (units/sec).
    pub velocity: f32,
    /// Target value.
    pub target: f32,
}

impl SpringState {
    /// Initializes a settled spring at `initial`.
    #[must_use]
    pub const fn settled(initial: f32) -> Self {
        let v = if initial.is_finite() { initial } else { 0.0 };
        Self {
            value: v,
            velocity: 0.0,
            target: v,
        }
    }

    /// Updates the target mid-flight while preserving instantaneous velocity.
    pub const fn retarget(&mut self, next_target: f32) {
        if next_target.is_finite() {
            self.target = next_target;
        }
    }

    /// Injects an external release velocity (e.g., from a touch swipe release).
    pub const fn impulse(&mut self, extra_velocity: f32) {
        if extra_velocity.is_finite() {
            self.velocity += extra_velocity;
        }
    }

    /// Returns `true` when position and velocity are within settle tolerances.
    #[must_use]
    pub const fn is_settled(&self) -> bool {
        (self.value - self.target).abs() <= SETTLE_POS_EPS && self.velocity.abs() <= SETTLE_VEL_EPS
    }

    /// Advances the spring using a precomputed [`SpringPropagator`]. Returns `true` if settled.
    #[inline]
    pub fn step_with_propagator(&mut self, prop: SpringPropagator) -> bool {
        let target = if self.target.is_finite() {
            self.target
        } else {
            0.0
        };
        self.target = target;
        if self.velocity == 0.0
            && self.value.to_bits() == target.to_bits()
            && self.value.is_finite()
        {
            return true;
        }
        if !self.value.is_finite() || !self.velocity.is_finite() {
            self.value = target;
            self.velocity = 0.0;
            return true;
        }
        let x0 = self.value - target;
        let v0 = self.velocity;
        let x = prop.m00 * x0 + prop.m01 * v0;
        let v = prop.m10 * x0 + prop.m11 * v0;
        self.value = target + x;
        self.velocity = v;
        if self.is_settled() {
            self.value = target;
            self.velocity = 0.0;
            true
        } else {
            false
        }
    }

    /// Advances the spring using the exact closed-form analytical harmonic solution.
    ///
    /// Unconditionally stable for any `dt` (no Euler explosion). Returns `true` if settled.
    #[inline]
    pub fn step(&mut self, dt_secs: f32, spec: SpringSpec, policy: MotionPolicy) -> bool {
        if matches!(policy, MotionPolicy::None) {
            let target = if self.target.is_finite() {
                self.target
            } else {
                0.0
            };
            self.target = target;
            self.value = target;
            self.velocity = 0.0;
            return true;
        }
        if self.velocity == 0.0
            && self.value.to_bits() == self.target.to_bits()
            && self.value.is_finite()
        {
            return true;
        }
        let Some(prop) = spec.propagator(dt_secs, policy) else {
            return self.is_settled();
        };
        self.step_with_propagator(prop)
    }
}

/// Parametric CSS-compatible cubic Bezier timing curve (`(x1, y1, x2, y2)`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CubicBezier {
    /// First control point X in `[0.0, 1.0]`.
    pub x1: f32,
    /// First control point Y.
    pub y1: f32,
    /// Second control point X in `[0.0, 1.0]`.
    pub x2: f32,
    /// Second control point Y.
    pub y2: f32,
}

impl CubicBezier {
    /// Constructs a custom cubic-Bezier curve `(x1, y1, x2, y2)`.
    #[must_use]
    pub const fn new(x1: f32, y1: f32, x2: f32, y2: f32) -> Self {
        Self { x1, y1, x2, y2 }
    }

    /// Standard emphasized decelerate-accelerate curve.
    pub const STANDARD: Self = Self {
        x1: 0.2,
        y1: 0.0,
        x2: 0.0,
        y2: 1.0,
    };
    /// Enter decelerate curve.
    pub const ENTER: Self = Self {
        x1: 0.0,
        y1: 0.0,
        x2: 0.2,
        y2: 1.0,
    };
    /// Exit accelerate curve.
    pub const EXIT: Self = Self {
        x1: 0.3,
        y1: 0.0,
        x2: 1.0,
        y2: 1.0,
    };

    /// Evaluates Y(t) for normalized progress `t` in `[0.0, 1.0]` via Newton-Raphson + bisection.
    #[must_use]
    pub fn sample(self, x: f32) -> f32 {
        if !x.is_finite() || x <= 0.0 {
            return 0.0;
        }
        if x >= 1.0 {
            return 1.0;
        }
        if (self.x1 - self.y1).abs() <= 1e-6 && (self.x2 - self.y2).abs() <= 1e-6 {
            return x;
        }
        let cx = 3.0 * self.x1;
        let bx = 3.0 * (self.x2 - self.x1) - cx;
        let ax = 1.0 - cx - bx;

        let mut lo = 0.0_f32;
        let mut hi = 1.0_f32;
        let mut t = x;
        for _ in 0..7 {
            let err = ((ax * t + bx) * t + cx) * t - x;
            if err.abs() < 1e-5 {
                break;
            }
            if err < 0.0 {
                lo = t;
            } else {
                hi = t;
            }
            let dx = (3.0 * ax * t + 2.0 * bx) * t + cx;
            let next = if dx.abs() > 1e-5 {
                t - err / dx
            } else {
                f32::midpoint(lo, hi)
            };
            t = if next > lo && next < hi {
                next
            } else {
                f32::midpoint(lo, hi)
            };
        }
        let cy = 3.0 * self.y1;
        let by = 3.0 * (self.y2 - self.y1) - cy;
        let ay = 1.0 - cy - by;
        ((ay * t + by) * t + cy) * t
    }
}

/// Standard easing functions (`#![no_std]`-safe).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum EaseCurve {
    /// Constant velocity.
    Linear,
    /// Quadratic ease-in.
    QuadIn,
    /// Quadratic ease-out.
    #[default]
    QuadOut,
    /// Quadratic ease-in-out.
    QuadInOut,
    /// Cubic ease-in.
    CubicIn,
    /// Cubic ease-out.
    CubicOut,
    /// Cubic ease-in-out.
    CubicInOut,
    /// Sine ease-in-out.
    SineInOut,
    /// Overshooting ease-out.
    BackOut,
    /// Exponential ease-out.
    ExpoOut,
    /// Discrete hold (steps from `0.0` to `1.0` at `t == 1.0`).
    Step,
    /// Custom cubic Bezier curve.
    Bezier(CubicBezier),
}

impl EaseCurve {
    /// Evaluates normalized progress `t` in `[0.0, 1.0]`.
    #[must_use]
    pub fn eval(self, t: f32) -> f32 {
        let t = if !t.is_finite() || t <= 0.0 {
            0.0
        } else if t >= 1.0 {
            1.0
        } else {
            t
        };
        match self {
            Self::Linear => t,
            Self::QuadIn => t * t,
            Self::QuadOut => {
                let u = 1.0 - t;
                1.0 - u * u
            }
            Self::QuadInOut => {
                if t < 0.5 {
                    2.0 * t * t
                } else {
                    let u = -2.0 * t + 2.0;
                    1.0 - u * u * 0.5
                }
            }
            Self::CubicIn => t * t * t,
            Self::CubicOut => {
                let u = 1.0 - t;
                1.0 - u * u * u
            }
            Self::CubicInOut => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    let u = -2.0 * t + 2.0;
                    1.0 - u * u * u * 0.5
                }
            }
            Self::SineInOut => {
                let (_, c) = fast_sincosf(core::f32::consts::PI * t);
                -(c - 1.0) * 0.5
            }
            Self::BackOut => {
                let c1 = 1.701_58_f32;
                let c3 = c1 + 1.0;
                let u = t - 1.0;
                let u2 = u * u;
                1.0 + c3 * u2 * u + c1 * u2
            }
            Self::ExpoOut => {
                if t >= 1.0 {
                    1.0
                } else {
                    1.0 - fast_exp2f(-10.0 * t)
                }
            }
            Self::Step => {
                if t >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
            Self::Bezier(b) => b.sample(t),
        }
    }
}

/// Theme-level motion tokens governing springs, curves, and durations.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MotionTokens {
    /// Instant micro-feedback duration in seconds.
    pub duration_instant: f32,
    /// Fast hover/focus/chip transition duration in seconds.
    pub duration_fast: f32,
    /// Standard panel/theme/overlay duration in seconds.
    pub duration_normal: f32,
    /// Expressive sheet/modal/route duration in seconds.
    pub duration_slow: f32,
    /// Snappy interaction spring (buttons, toggles, indicators).
    pub spring_snappy: SpringSpec,
    /// Smooth critically-damped layout/tab spring.
    pub spring_smooth: SpringSpec,
    /// Gentle spatial overlay/sheet spring.
    pub spring_gentle: SpringSpec,
    /// Standard emphasized Bezier curve.
    pub ease_standard: CubicBezier,
    /// Enter decelerate curve.
    pub ease_enter: CubicBezier,
    /// Exit accelerate curve.
    pub ease_exit: CubicBezier,
}

impl Default for MotionTokens {
    fn default() -> Self {
        Self {
            duration_instant: 0.06,
            duration_fast: 0.14,
            duration_normal: 0.24,
            duration_slow: 0.38,
            spring_snappy: SpringSpec::SNAPPY,
            spring_smooth: SpringSpec::SMOOTH,
            spring_gentle: SpringSpec::GENTLE,
            ease_standard: CubicBezier::STANDARD,
            ease_enter: CubicBezier::ENTER,
            ease_exit: CubicBezier::EXIT,
        }
    }
}

/// Enter / exit lifecycle state for `Presence`-managed widgets (`Modal`, `Drawer`, `If`, `Toast`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PresencePhase {
    /// Mounting / animating into view.
    Entering,
    /// Fully visible and interactive.
    #[default]
    Entered,
    /// Playing exit transition (`Pickable::IGNORE` until complete).
    Exiting,
    /// Hidden or ready to despawn.
    Exited,
}

/// Stagger delay schedule for cascaded menu/list entrances.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StaggerPlan {
    /// Delay per item in seconds.
    pub step_secs: f32,
    /// Maximum capped delay in seconds so long lists never feel sluggish.
    pub max_delay_secs: f32,
}

impl Default for StaggerPlan {
    fn default() -> Self {
        Self {
            step_secs: 0.032,
            max_delay_secs: 0.22,
        }
    }
}

impl StaggerPlan {
    /// Computes the capped start delay for `index`, returning `0.0` under `Reduced`/`None`.
    #[must_use]
    pub fn delay_for(self, index: usize, policy: MotionPolicy) -> f32 {
        if !matches!(policy, MotionPolicy::Full) {
            return 0.0;
        }
        let step = if self.step_secs.is_finite() && self.step_secs > 0.0 {
            self.step_secs
        } else {
            0.0
        };
        let cap = if self.max_delay_secs.is_finite() && self.max_delay_secs >= 0.0 {
            self.max_delay_secs
        } else {
            0.0
        };
        let [lo, hi, ..] = index.min(usize::from(u16::MAX)).to_le_bytes();
        let idx_f = f32::from(u16::from_le_bytes([lo, hi]));
        (idx_f * step).min(cap)
    }
}

/// Inverted FLIP delta between a previous and current layout rectangle (`x, y, w, h`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FlipDelta {
    /// Horizontal offset from new layout center back to previous center (logical px).
    pub dx: f32,
    /// Vertical offset from new layout center back to previous center (logical px).
    pub dy: f32,
    /// Horizontal scale ratio (`prev_w / next_w`).
    pub sx: f32,
    /// Vertical scale ratio (`prev_h / next_h`).
    pub sy: f32,
}

impl FlipDelta {
    /// Computes the FLIP inversion transform from previous `(cx, cy, w, h)` to new `(cx, cy, w, h)`.
    #[must_use]
    pub fn between(prev: [f32; 4], next: [f32; 4]) -> Self {
        let sx = if next[2] > 1.0 && prev[2] > 0.0 {
            (prev[2] / next[2]).clamp(0.1, 10.0)
        } else {
            1.0
        };
        let sy = if next[3] > 1.0 && prev[3] > 0.0 {
            (prev[3] / next[3]).clamp(0.1, 10.0)
        } else {
            1.0
        };
        Self {
            dx: prev[0] - next[0],
            dy: prev[1] - next[1],
            sx,
            sy,
        }
    }

    /// Returns `true` if the delta exceeds sub-pixel jitter thresholds.
    #[must_use]
    pub const fn is_significant(self) -> bool {
        self.dx.abs() > 0.5
            || self.dy.abs() > 0.5
            || (self.sx - 1.0).abs() > 0.01
            || (self.sy - 1.0).abs() > 0.01
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analytical_spring_preserves_velocity_and_handles_dt_spikes() {
        let mut s = SpringState::settled(0.0);
        s.retarget(100.0);
        // Step partway, build positive velocity, then retarget mid-flight.
        for _ in 0..4 {
            s.step(0.016, SpringSpec::SNAPPY, MotionPolicy::Full);
        }
        assert!(s.velocity > 10.0);
        let vel_before = s.velocity;
        s.retarget(20.0);
        assert!((s.velocity - vel_before).abs() < f32::EPSILON);

        // Extreme hitch dt must never explode or NaN.
        for _ in 0..80 {
            s.step(0.5, SpringSpec::SMOOTH, MotionPolicy::Full);
            assert!(s.value.is_finite() && s.velocity.is_finite());
        }
        assert!(s.is_settled());
        assert!((s.value - 20.0).abs() < 1e-3);
    }

    #[test]
    fn bezier_and_flip_delta_are_monotonic_and_safe() {
        let a = CubicBezier::STANDARD.sample(0.25);
        let b = CubicBezier::STANDARD.sample(0.75);
        assert!(a > 0.0 && b > a && b < 1.0);
        let flip = FlipDelta::between([100.0, 40.0, 80.0, 32.0], [220.0, 40.0, 120.0, 32.0]);
        assert!(flip.is_significant());
        assert!((flip.dx + 120.0).abs() < 1e-4);
    }
}
