//! Declarative [`MotionPose`], [`MotionPreset`], non-ghosting [`OpacityEnvelope`], and
//! SIMD-evaluated [`KeyframeClip`] timelines (`#![no_std]`-safe).

use alloc::{vec, vec::Vec};

use glam::Vec4;
use serde::{Deserialize, Serialize};

use super::{EaseCurve, MotionPolicy, SpringSpec, StaggerPlan};
use crate::i18n::TextDirection;

const FADE_THROUGH_OUT_SPAN: f32 = 0.30;
const FADE_THROUGH_IN_START: f32 = 0.36;
const COVER_INCOMING_FULL_AT: f32 = 0.36;
const MIN_TIMELINE_DUR_SECS: f32 = 0.001;

/// Opacity transfer curve mapping normalized [`Presence`](crate::PresencePhase) progress `p`
/// (`0.0` hidden .. `1.0` fully present) to visual subtree alpha (`0.0..=1.0`).
///
/// Prevents muddy 50%/50% double-exposed text and raw backdrop flashes during route transitions.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum OpacityEnvelope {
    /// Linear `1:1` mapping (`alpha = p`) for standard modals, toasts, and crossfades.
    #[default]
    Standard,
    /// Incoming cover slide/sheet: reaches full `1.0` opacity quickly by `p = 0.38` so the
    /// entering surface glides over the covered route cleanly without see-through ghosting.
    CoverIncoming,
    /// Outgoing covered route underneath a push/sheet: dims calmly from `1.0` down to `min_alpha`
    /// (e.g. `0.58`) so the backdrop never flashes through before the covered slot unmounts.
    CoveredUnderlay {
        /// Minimum alpha held at `p = 0.0` (`0.0..=1.0`).
        min_alpha: f32,
    },
    /// Incoming `FadeThrough` / `SharedAxis` phase: stays `0.0` while the outgoing route clears
    /// (`0.0..0.34`), then fades smoothly to `1.0` across `0.34..1.0`.
    FadeThroughIn,
    /// Outgoing `FadeThrough` / `SharedAxis` phase: fades cleanly from `1.0` to `0.0` in the
    /// first third of exit (`p: 1.0 -> 0.66`), staying `0.0` for the remainder (zero overlap).
    FadeThroughOut,
}

impl OpacityEnvelope {
    /// Evaluates effective opacity in `[0.0, 1.0]` at normalized presence progress `progress`.
    #[inline]
    #[must_use]
    pub fn eval(self, progress: f32) -> f32 {
        let p = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        match self {
            Self::Standard => p,
            Self::CoverIncoming => {
                let u = (p / COVER_INCOMING_FULL_AT).clamp(0.0, 1.0);
                1.0 - (1.0 - u) * (1.0 - u)
            }
            Self::CoveredUnderlay { min_alpha } => {
                let lo = if min_alpha.is_finite() {
                    min_alpha.clamp(0.0, 1.0)
                } else {
                    0.55
                };
                lo + (1.0 - lo) * p
            }
            Self::FadeThroughIn => {
                if p <= FADE_THROUGH_IN_START {
                    0.0
                } else {
                    let u = ((p - FADE_THROUGH_IN_START) / (1.0 - FADE_THROUGH_IN_START))
                        .clamp(0.0, 1.0);
                    1.0 - (1.0 - u) * (1.0 - u)
                }
            }
            Self::FadeThroughOut => {
                // On exit `p` travels `1.0 -> 0.0`; clear completely before `FadeThroughIn` begins.
                let floor = 1.0 - FADE_THROUGH_OUT_SPAN;
                if p <= floor {
                    0.0
                } else {
                    ((p - floor) / FADE_THROUGH_OUT_SPAN).clamp(0.0, 1.0)
                }
            }
        }
    }
}

/// GPU-friendly 2D transform + opacity pose driving `UiTransform` and `SubtreeOpacity` with zero
/// Taffy layout reflow.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MotionPose {
    /// Logical `[x, y]` translation offset in `px`.
    pub offset: [f32; 2],
    /// Non-uniform 2D scale `[sx, sy]` (`[1.0, 1.0]` at rest).
    pub scale: [f32; 2],
    /// Clockwise rotation in radians (`0.0` at rest).
    pub rotation: f32,
    /// Multiplicative subtree opacity (`0.0..=1.0`, `1.0` at rest).
    pub opacity: f32,
}

impl Default for MotionPose {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl MotionPose {
    /// Identity rest pose (`offset = 0`, `scale = 1`, `rotation = 0`, `opacity = 1`).
    pub const IDENTITY: Self = Self {
        offset: [0.0, 0.0],
        scale: [1.0, 1.0],
        rotation: 0.0,
        opacity: 1.0,
    };

    /// Creates an identity pose ready for fluent builder chaining.
    #[must_use]
    pub const fn new() -> Self {
        Self::IDENTITY
    }

    /// Sets logical `[x, y]` translation offset in `px`.
    #[must_use]
    pub const fn offset(mut self, x: f32, y: f32) -> Self {
        self.offset = [x, y];
        self
    }

    /// Sets uniform scale (`s, s`).
    #[must_use]
    pub const fn scale(mut self, s: f32) -> Self {
        self.scale = [s, s];
        self
    }

    /// Sets non-uniform 2D scale `(sx, sy)`.
    #[must_use]
    pub const fn scale_2d(mut self, sx: f32, sy: f32) -> Self {
        self.scale = [sx, sy];
        self
    }

    /// Sets rotation in radians.
    #[must_use]
    pub const fn rotate_rad(mut self, radians: f32) -> Self {
        self.rotation = radians;
        self
    }

    /// Sets rotation in degrees.
    #[must_use]
    pub const fn rotate_deg(mut self, degrees: f32) -> Self {
        self.rotation = degrees.to_radians();
        self
    }

    /// Sets subtree opacity in `0.0..=1.0`.
    #[must_use]
    pub const fn opacity(mut self, alpha: f32) -> Self {
        self.opacity = alpha.clamp(0.0, 1.0);
        self
    }

    /// SIMD-interpolates smoothly between `self` and `other` at factor `t` (honoring `policy`).
    #[inline]
    #[must_use]
    pub fn lerp(self, other: Self, t: f32, policy: MotionPolicy) -> Self {
        if !matches!(policy, MotionPolicy::Full) {
            return Self {
                offset: [0.0, 0.0],
                scale: [1.0, 1.0],
                rotation: 0.0,
                opacity: (self.opacity + (other.opacity - self.opacity) * t).clamp(0.0, 1.0),
            };
        }
        let a = Vec4::new(self.offset[0], self.offset[1], self.scale[0], self.scale[1]);
        let b = Vec4::new(
            other.offset[0],
            other.offset[1],
            other.scale[0],
            other.scale[1],
        );
        let m = a + (b - a) * t;
        Self {
            offset: [m.x, m.y],
            scale: [m.z, m.w],
            rotation: self.rotation + (other.rotation - self.rotation) * t,
            opacity: (self.opacity + (other.opacity - self.opacity) * t).clamp(0.0, 1.0),
        }
    }
}

/// Declarative, composable entrance & presence motion preset attachable to any VUT widget via
/// `.enter(MotionPreset::fade_up())` or `.enter(MotionPreset::fade_up().stagger(i))`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MotionPreset {
    /// Hidden/initial translation offset in logical `px` (`x` mirrors automatically when `mirror_inline` is `true`).
    pub offset: [f32; 2],
    /// Hidden/initial uniform scale (`1.0` = no scale change).
    pub scale: f32,
    /// Whether horizontal `offset[0]` mirrors automatically under `TextDirection::Rtl`.
    pub mirror_inline: bool,
    /// Analytical damped-harmonic spring governing the transition.
    pub spring: SpringSpec,
    /// Opacity envelope across the transition.
    pub envelope: OpacityEnvelope,
    /// Optional start delay in seconds (`0.0` immediate, suppressed automatically under `Reduced`/`None`).
    pub delay_secs: f32,
}

impl Default for MotionPreset {
    fn default() -> Self {
        Self::fade_up()
    }
}

impl MotionPreset {
    /// Pure calm opacity fade (`0.0 -> 1.0`, zero spatial movement).
    #[must_use]
    pub const fn fade() -> Self {
        Self {
            offset: [0.0, 0.0],
            scale: 1.0,
            mirror_inline: false,
            spring: SpringSpec::SMOOTH,
            envelope: OpacityEnvelope::Standard,
            delay_secs: 0.0,
        }
    }

    /// Subtle upward rise + fade (`10 px` upward settle, critically damped `SpringSpec::SMOOTH`).
    #[must_use]
    pub const fn fade_up() -> Self {
        Self {
            offset: [0.0, 10.0],
            scale: 1.0,
            mirror_inline: false,
            spring: SpringSpec::SMOOTH,
            envelope: OpacityEnvelope::Standard,
            delay_secs: 0.0,
        }
    }

    /// Subtle downward drop + fade (`-10 px`, ideal for dropdowns, banners, and top bars).
    #[must_use]
    pub const fn fade_down() -> Self {
        Self {
            offset: [0.0, -10.0],
            scale: 1.0,
            mirror_inline: false,
            spring: SpringSpec::SNAPPY,
            envelope: OpacityEnvelope::Standard,
            delay_secs: 0.0,
        }
    }

    /// RTL-aware inline glide + fade (`+distance_px` from trailing edge in LTR, `-distance_px` in RTL).
    #[must_use]
    pub const fn slide_inline(distance_px: f32) -> Self {
        Self {
            offset: [distance_px, 0.0],
            scale: 1.0,
            mirror_inline: true,
            spring: SpringSpec::SMOOTH,
            envelope: OpacityEnvelope::Standard,
            delay_secs: 0.0,
        }
    }

    /// Restrained modal/popover scale + fade (`0.96 -> 1.0`, `+6 px` rise).
    #[must_use]
    pub const fn pop() -> Self {
        Self {
            offset: [0.0, 6.0],
            scale: 0.96,
            mirror_inline: false,
            spring: SpringSpec::SNAPPY,
            envelope: OpacityEnvelope::Standard,
            delay_secs: 0.0,
        }
    }

    /// Clean `FadeThrough` entrance (`0.96 -> 1.0`, deferred fade-in with zero overlap).
    #[must_use]
    pub const fn fade_through() -> Self {
        Self {
            offset: [0.0, 0.0],
            scale: 0.96,
            mirror_inline: false,
            spring: SpringSpec::SMOOTH,
            envelope: OpacityEnvelope::FadeThroughIn,
            delay_secs: 0.0,
        }
    }

    /// Bottom-sheet upward slide (`+distance_px`, gentle critically-damped settle).
    #[must_use]
    pub const fn sheet_up(distance_px: f32) -> Self {
        Self {
            offset: [0.0, distance_px],
            scale: 1.0,
            mirror_inline: false,
            spring: SpringSpec::GENTLE,
            envelope: OpacityEnvelope::CoverIncoming,
            delay_secs: 0.0,
        }
    }

    /// Overrides the spring dynamics.
    #[must_use]
    pub const fn spring(mut self, spring: SpringSpec) -> Self {
        self.spring = spring;
        self
    }

    /// Overrides the initial hidden translation offset `(x, y)` in logical `px`.
    #[must_use]
    pub const fn offset(mut self, x: f32, y: f32) -> Self {
        self.offset = [x, y];
        self
    }

    /// Overrides the initial hidden uniform scale (`0.05..=4.0`).
    #[must_use]
    pub const fn scale(mut self, scale: f32) -> Self {
        self.scale = scale.clamp(0.05, 4.0);
        self
    }

    /// Overrides the opacity choreography envelope.
    #[must_use]
    pub const fn envelope(mut self, envelope: OpacityEnvelope) -> Self {
        self.envelope = envelope;
        self
    }

    /// Adds a start delay in seconds (ignored automatically under `MotionPolicy::Reduced`/`None`).
    #[must_use]
    pub const fn delay(mut self, delay_secs: f32) -> Self {
        self.delay_secs = if delay_secs.is_finite() && delay_secs > 0.0 {
            delay_secs
        } else {
            0.0
        };
        self
    }

    /// Applies the default capped list/grid stagger delay (`28 ms` step, `220 ms` cap) for item `index`.
    #[must_use]
    pub fn stagger(self, index: usize) -> Self {
        self.stagger_with(index, StaggerPlan::default())
    }

    /// Applies a custom [`StaggerPlan`] delay for item `index`.
    #[must_use]
    pub fn stagger_with(mut self, index: usize, plan: StaggerPlan) -> Self {
        self.delay_secs += plan.delay_for(index, MotionPolicy::Full);
        self
    }

    /// Resolves `(signed_offset, effective_scale, effective_delay)` for `(direction, policy)`.
    #[inline]
    #[must_use]
    pub fn resolve(self, direction: TextDirection, policy: MotionPolicy) -> ([f32; 2], f32, f32) {
        if !matches!(policy, MotionPolicy::Full) {
            return ([0.0, 0.0], 1.0, 0.0);
        }
        let sx = if self.mirror_inline {
            self.offset[0] * direction.inline_sign()
        } else {
            self.offset[0]
        };
        ([sx, self.offset[1]], self.scale, self.delay_secs.max(0.0))
    }
}

/// Playback mode for a declarative [`KeyframeClip`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum KeyframePlayback {
    /// Plays once and settles cleanly at the final keyframe (`0 Hz` idle after finish).
    #[default]
    Once,
    /// Wraps seamlessly from `0.0` to `duration_secs` (pauses calmly under `MotionPolicy::Reduced`).
    Loop,
    /// Alternates smoothly forward (`0 -> 1`) and reverse (`1 -> 0`).
    PingPong,
}

/// Single keyframe stop inside a [`KeyframeClip`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PoseKeyframe {
    /// Normalized timestamp in `0.0..=1.0`.
    pub at: f32,
    /// Target [`MotionPose`] at `at`.
    pub pose: MotionPose,
    /// Easing curve applied across the segment starting at this stop.
    pub ease: EaseCurve,
}

/// Declarative multi-stop GPU transform + opacity keyframe timeline (`#![no_std]`-safe).
///
/// # Example
/// ```
/// use vut_core::{EaseCurve, KeyframeClip, MotionPolicy, MotionPose};
///
/// let clip = KeyframeClip::once(0.32)
///     .at(
///         0.0,
///         MotionPose::new().offset(0.0, 12.0).opacity(0.0),
///         EaseCurve::CubicOut,
///     )
///     .at(
///         0.65,
///         MotionPose::new().offset(0.0, -1.5).opacity(1.0),
///         EaseCurve::SineInOut,
///     )
///     .at(1.0, MotionPose::IDENTITY, EaseCurve::Linear);
/// let mid = clip.sample_at(0.16, MotionPolicy::Full);
/// assert!(mid.opacity > 0.5 && mid.offset[1] < 6.0);
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyframeClip {
    /// Total duration of one pass in seconds.
    pub duration_secs: f32,
    /// Optional initial start delay in seconds.
    pub delay_secs: f32,
    /// Playback repetition mode.
    pub playback: KeyframePlayback,
    /// Ordered keyframe stops (`at` in `0.0..=1.0`).
    pub stops: Vec<PoseKeyframe>,
}

impl KeyframeClip {
    /// Starts a one-shot keyframe clip of `duration_secs`.
    #[must_use]
    pub const fn once(duration_secs: f32) -> Self {
        Self::with_playback(duration_secs, KeyframePlayback::Once)
    }

    /// Starts a seamlessly looping keyframe clip of `duration_secs`.
    #[must_use]
    pub const fn looping(duration_secs: f32) -> Self {
        Self::with_playback(duration_secs, KeyframePlayback::Loop)
    }

    /// Starts a ping-pong alternating keyframe clip of `duration_secs`.
    #[must_use]
    pub const fn ping_pong(duration_secs: f32) -> Self {
        Self::with_playback(duration_secs, KeyframePlayback::PingPong)
    }

    const fn with_playback(duration_secs: f32, playback: KeyframePlayback) -> Self {
        let dur = if duration_secs.is_finite() && duration_secs >= MIN_TIMELINE_DUR_SECS {
            duration_secs
        } else {
            0.24
        };
        Self {
            duration_secs: dur,
            delay_secs: 0.0,
            playback,
            stops: vec![],
        }
    }

    /// Subtle attention nudge (`±5 px` horizontal damped shake, e.g., when a pop guard blocks exit).
    #[must_use]
    pub fn subtle_shake() -> Self {
        Self::once(0.28)
            .at(0.0, MotionPose::IDENTITY, EaseCurve::SineInOut)
            .at(
                0.22,
                MotionPose::new().offset(-5.0, 0.0),
                EaseCurve::SineInOut,
            )
            .at(
                0.50,
                MotionPose::new().offset(4.0, 0.0),
                EaseCurve::SineInOut,
            )
            .at(
                0.76,
                MotionPose::new().offset(-2.0, 0.0),
                EaseCurve::SineInOut,
            )
            .at(1.0, MotionPose::IDENTITY, EaseCurve::Linear)
    }

    /// Calm ambient breathing pulse (`1.0 -> 1.025 -> 1.0`, pauses under `MotionPolicy::Reduced`).
    #[must_use]
    pub fn gentle_pulse(period_secs: f32) -> Self {
        Self::ping_pong(period_secs * 0.5)
            .at(0.0, MotionPose::IDENTITY, EaseCurve::SineInOut)
            .at(1.0, MotionPose::new().scale(1.025), EaseCurve::SineInOut)
    }

    /// Sets start delay in seconds.
    #[must_use]
    pub const fn delay(mut self, delay_secs: f32) -> Self {
        self.delay_secs = if delay_secs.is_finite() && delay_secs > 0.0 {
            delay_secs
        } else {
            0.0
        };
        self
    }

    /// Appends a keyframe stop at normalized progress `at` (`0.0..=1.0`), keeping stops sorted.
    #[must_use]
    pub fn at(mut self, at: f32, pose: MotionPose, ease: EaseCurve) -> Self {
        let clamped = if at.is_finite() {
            at.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let stop = PoseKeyframe {
            at: clamped,
            pose,
            ease,
        };
        let pos = self.stops.partition_point(|s| s.at <= clamped);
        self.stops.insert(pos, stop);
        self
    }

    /// Returns `true` when playback is still advancing at `elapsed_secs` under `policy`.
    #[must_use]
    pub fn is_active_at(&self, elapsed_secs: f32, policy: MotionPolicy) -> bool {
        if self.stops.is_empty() || matches!(policy, MotionPolicy::None) {
            return false;
        }
        match self.playback {
            KeyframePlayback::Once => elapsed_secs < self.delay_secs + self.duration_secs,
            KeyframePlayback::Loop | KeyframePlayback::PingPong => {
                matches!(policy, MotionPolicy::Full)
            }
        }
    }

    /// Evaluates [`MotionPose`] at `elapsed_secs` using 4-lane SIMD interpolation and `policy`.
    #[must_use]
    pub fn sample_at(&self, elapsed_secs: f32, policy: MotionPolicy) -> MotionPose {
        let Some(&first) = self.stops.first() else {
            return MotionPose::IDENTITY;
        };
        let last = self.stops.last().copied().unwrap_or(first);
        if matches!(policy, MotionPolicy::None) {
            return MotionPose {
                offset: [0.0, 0.0],
                scale: [1.0, 1.0],
                rotation: 0.0,
                opacity: match self.playback {
                    KeyframePlayback::Once => last.pose.opacity,
                    KeyframePlayback::Loop | KeyframePlayback::PingPong => 1.0,
                },
            };
        }
        if matches!(policy, MotionPolicy::Reduced)
            && matches!(
                self.playback,
                KeyframePlayback::Loop | KeyframePlayback::PingPong
            )
        {
            return MotionPose::IDENTITY;
        }

        let delay = if matches!(policy, MotionPolicy::Full) {
            self.delay_secs
        } else {
            0.0
        };
        let local = elapsed_secs - delay;
        if local <= 0.0 {
            return first.pose.lerp(first.pose, 0.0, policy);
        }
        let dur = self.duration_secs.max(MIN_TIMELINE_DUR_SECS);
        let p = match self.playback {
            KeyframePlayback::Once => (local / dur).clamp(0.0, 1.0),
            KeyframePlayback::Loop => wrap_unit(local / dur),
            KeyframePlayback::PingPong => {
                let raw = local / dur;
                let two_cycle = raw - libm::floorf(raw * 0.5) * 2.0;
                if two_cycle <= 1.0 {
                    two_cycle
                } else {
                    2.0 - two_cycle
                }
            }
        };
        self.sample_normalized(p, policy)
    }

    /// Evaluates [`MotionPose`] at normalized progress `p` in `[0.0, 1.0]`.
    #[must_use]
    pub fn sample_normalized(&self, p: f32, policy: MotionPolicy) -> MotionPose {
        let Some(&first) = self.stops.first() else {
            return MotionPose::IDENTITY;
        };
        if self.stops.len() == 1 || p <= first.at {
            return first.pose.lerp(first.pose, 0.0, policy);
        }
        for pair in self.stops.windows(2) {
            let a = pair[0];
            let b = pair[1];
            if p <= b.at {
                let span = b.at - a.at;
                if span <= 1.0e-6 {
                    return b.pose.lerp(b.pose, 1.0, policy);
                }
                let u = ((p - a.at) / span).clamp(0.0, 1.0);
                let eased = a.ease.eval(u);
                return a.pose.lerp(b.pose, eased, policy);
            }
        }
        let end = self.stops.last().copied().unwrap_or(first).pose;
        end.lerp(end, 1.0, policy)
    }
}

#[inline]
fn wrap_unit(x: f32) -> f32 {
    (x - libm::floorf(x)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fade_through_envelopes_have_zero_mid_transition_ghost_overlap() {
        // When `t` progresses symmetrically (in: 0->1, out: 1->0), outgoing reaches 0 before
        // incoming rises above 0.
        for step in 0_u8..=20 {
            let p_in = f32::from(step) / 20.0;
            let p_out = 1.0 - p_in;
            let a_in = OpacityEnvelope::FadeThroughIn.eval(p_in);
            let a_out = OpacityEnvelope::FadeThroughOut.eval(p_out);
            assert!(
                a_in == 0.0 || a_out == 0.0,
                "at p_in={p_in}: a_in={a_in}, a_out={a_out} must not double-expose"
            );
        }
        assert!((OpacityEnvelope::FadeThroughIn.eval(1.0) - 1.0).abs() < 1e-5);
        assert!((OpacityEnvelope::FadeThroughOut.eval(1.0) - 1.0).abs() < 1e-5);
    }

    #[test]
    fn motion_preset_mirrors_rtl_and_respects_reduced_motion() {
        let p = MotionPreset::slide_inline(24.0).stagger(3);
        let (ltr, _, d_ltr) = p.resolve(TextDirection::Ltr, MotionPolicy::Full);
        let (rtl, _, _) = p.resolve(TextDirection::Rtl, MotionPolicy::Full);
        let (red, sc_red, d_red) = p.resolve(TextDirection::Ltr, MotionPolicy::Reduced);
        assert!((ltr[0] - 24.0).abs() < 1e-5);
        assert!((rtl[0] + 24.0).abs() < 1e-5);
        assert!(d_ltr > 0.05);
        assert_eq!(red, [0.0, 0.0]);
        assert!((sc_red - 1.0).abs() < 1e-5);
        assert_eq!(d_red, 0.0);
    }
}
