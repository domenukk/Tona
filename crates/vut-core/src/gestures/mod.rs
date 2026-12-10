//! Pure `#![no_std]` multi-pointer touch, stylus, and mouse gesture recognizers.
//!
//! Covers `48 dp` hit-slop expansion, tap-vs-scroll slop disambiguation, pinch-zoom,
//! swipe-dismiss, kinetic inertia scrolling, and semantic haptic events.

use serde::{Deserialize, Serialize};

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
fn fast_exp_neg(x: f32) -> f32 {
    let z = -x * core::f32::consts::LOG2_E;
    if z <= -126.0 {
        return 0.0;
    }
    if z >= 127.0 {
        return f32::INFINITY;
    }
    let kf = if z >= 0.0 { z + 0.5 } else { z - 0.5 };
    let k = kf as i32;
    let r = (z - (k as f32)) * core::f32::consts::LN_2;
    let poly =
        1.0 + r * (1.0 + r * (0.5 + r * ((1.0 / 6.0) + r * ((1.0 / 24.0) + r * (1.0 / 120.0)))));
    poly * f32::from_bits((k + 127).cast_unsigned() << 23)
}

/// Default touch drag slop threshold (`8 dp`) before handing capture to a parent scroll view.
pub const DEFAULT_TOUCH_SLOP_PX: f32 = 8.0;
/// Default long-press activation delay (`0.45 s`).
pub const DEFAULT_LONG_PRESS_SECS: f32 = 0.45;
/// Minimum WCAG 2.2 / HIG / GM3 touch hit target dimension (`48 dp`).
pub const MIN_TOUCH_TARGET_PX: f32 = 48.0;

/// Opaque cross-platform pointer identifier (mouse = `0`, touch finger IDs = `1..`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub struct PointerIdKey(pub u64);

/// Independent touch hit-target padding added around visually compact controls.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct HitSlop {
    /// Extra top hit padding in logical px.
    pub top: f32,
    /// Extra right hit padding in logical px.
    pub right: f32,
    /// Extra bottom hit padding in logical px.
    pub bottom: f32,
    /// Extra left hit padding in logical px.
    pub left: f32,
}

impl HitSlop {
    /// Computes symmetric hit slop guaranteeing at least `min_size_px` (`48 dp` in touch mode).
    #[must_use]
    pub fn ensure_min_target(visual_size: [f32; 2], min_size_px: f32) -> Self {
        let min_sz = min_size_px.max(0.0);
        let pad_x = ((min_sz - visual_size[0]).max(0.0)) * 0.5;
        let pad_y = ((min_sz - visual_size[1]).max(0.0)) * 0.5;
        Self {
            top: pad_y,
            right: pad_x,
            bottom: pad_y,
            left: pad_x,
        }
    }

    /// Tests whether `point` hits a box `[left, top, width, height]` expanded by `self`.
    #[must_use]
    pub fn contains_point(self, rect: [f32; 4], point: [f32; 2]) -> bool {
        point[0] >= rect[0] - self.left
            && point[0] <= rect[0] + rect[2] + self.right
            && point[1] >= rect[1] - self.top
            && point[1] <= rect[1] + rect[3] + self.bottom
    }
}

/// Lifecycle phase of an active gesture recognizer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GesturePhase {
    /// Waiting for pointer down.
    #[default]
    Idle,
    /// Within slop threshold (could become tap, long-press, or drag/scroll).
    Pending,
    /// Actively recognized and capturing pointer updates.
    Active,
    /// Handed off / cancelled (e.g., child button yields to scrolling parent).
    Cancelled,
}

/// Resolution emitted by [`ScrollSlopTracker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureDecision {
    /// Still within slop radius; keep waiting.
    Pending,
    /// Triggered long press without crossing slop.
    LongPress,
    /// Crossed slop primarily horizontally (yield to horizontal slider/carousel/swipe).
    HorizontalDrag,
    /// Crossed slop primarily vertically (yield to vertical `ScrollView` / cancel child tap).
    VerticalDrag,
    /// Released inside slop before long-press -> clean tap!
    Tap,
}

/// Dominant axis captured once a pointer crosses touch slop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragAxis {
    /// Predominantly vertical pan/scroll drag.
    Vertical,
    /// Predominantly horizontal swipe/slider drag.
    Horizontal,
}

/// Per-pointer tap vs. long-press vs. directional scroll/drag disambiguator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollSlopTracker {
    /// Bound pointer ID.
    pub pointer: PointerIdKey,
    /// Origin coordinates `[x, y]` in logical px.
    pub start_pos: [f32; 2],
    /// Most recent pointer coordinates `[x, y]` in logical px.
    pub last_pos: [f32; 2],
    /// Exponentially smoothed pointer velocity `[vx, vy]` in px/sec.
    pub velocity: [f32; 2],
    /// Captured drag axis once the pointer escalates to a drag gesture.
    pub active_axis: Option<DragAxis>,
    /// Elapsed hold duration in seconds.
    pub elapsed_secs: f32,
    /// Slop threshold in logical px.
    pub slop_px: f32,
    /// Long-press threshold in seconds.
    pub long_press_secs: f32,
    /// Current recognizer phase.
    pub phase: GesturePhase,
}

impl ScrollSlopTracker {
    /// Begins tracking a pointer press at `start_pos`.
    #[must_use]
    pub const fn begin(pointer: PointerIdKey, start_pos: [f32; 2]) -> Self {
        Self {
            pointer,
            start_pos,
            last_pos: start_pos,
            velocity: [0.0, 0.0],
            active_axis: None,
            elapsed_secs: 0.0,
            slop_px: DEFAULT_TOUCH_SLOP_PX,
            long_press_secs: DEFAULT_LONG_PRESS_SECS,
            phase: GesturePhase::Pending,
        }
    }

    /// Updates incremental delta and smoothed velocity for an already-active drag gesture.
    /// Returns `Some(([dx, dy], vertical))` when this tracker is actively dragging.
    pub fn track_drag_motion(&mut self, pos: [f32; 2], dt_secs: f32) -> Option<([f32; 2], bool)> {
        let axis = self.active_axis?;
        let delta = [pos[0] - self.last_pos[0], pos[1] - self.last_pos[1]];
        self.last_pos = pos;
        if dt_secs.is_finite() && dt_secs > 1e-4 {
            let horiz_vel = (delta[0] / dt_secs).clamp(-6000.0, 6000.0);
            let vert_vel = (delta[1] / dt_secs).clamp(-6000.0, 6000.0);
            self.velocity[0] = self.velocity[0] * 0.4 + horiz_vel * 0.6;
            self.velocity[1] = self.velocity[1] * 0.4 + vert_vel * 0.6;
        }
        Some((delta, matches!(axis, DragAxis::Vertical)))
    }

    /// Processes pointer motion and elapsed time; returns a decisive handoff as soon as resolved.
    pub fn update(&mut self, pos: [f32; 2], dt_secs: f32) -> GestureDecision {
        if self.phase != GesturePhase::Pending {
            return GestureDecision::Pending;
        }
        if dt_secs.is_finite() && dt_secs > 0.0 {
            self.elapsed_secs += dt_secs;
        }
        let dx = pos[0] - self.start_pos[0];
        let dy = pos[1] - self.start_pos[1];
        let slop = self.slop_px.max(0.0);
        if dx * dx + dy * dy >= slop * slop {
            self.phase = GesturePhase::Active;
            let horiz_step = pos[0] - self.last_pos[0];
            let vert_step = pos[1] - self.last_pos[1];
            self.last_pos = pos;
            if dt_secs.is_finite() && dt_secs > 1e-4 {
                self.velocity = [
                    (horiz_step / dt_secs).clamp(-6000.0, 6000.0),
                    (vert_step / dt_secs).clamp(-6000.0, 6000.0),
                ];
            }
            if dy.abs() >= dx.abs() {
                self.active_axis = Some(DragAxis::Vertical);
                GestureDecision::VerticalDrag
            } else {
                self.active_axis = Some(DragAxis::Horizontal);
                GestureDecision::HorizontalDrag
            }
        } else if self.elapsed_secs >= self.long_press_secs {
            self.phase = GesturePhase::Active;
            self.last_pos = pos;
            GestureDecision::LongPress
        } else {
            self.last_pos = pos;
            GestureDecision::Pending
        }
    }

    /// Processes pointer release; emits `Tap` only if never escalated to scroll/drag/long-press.
    pub const fn finish(&mut self) -> GestureDecision {
        if matches!(self.phase, GesturePhase::Pending) {
            self.phase = GesturePhase::Idle;
            GestureDecision::Tap
        } else {
            self.phase = GesturePhase::Idle;
            GestureDecision::Pending
        }
    }
}

/// Two-finger pinch-zoom + simultaneous pan solver (`ZoomableView`, maps, timelines).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PinchState {
    /// Active primary finger `(id, [x, y])`.
    pub finger_a: Option<(PointerIdKey, [f32; 2])>,
    /// Active secondary finger `(id, [x, y])`.
    pub finger_b: Option<(PointerIdKey, [f32; 2])>,
    last_distance: f32,
    last_centroid: [f32; 2],
}

impl PinchState {
    /// Registers or updates a touch finger; returns `(scale_ratio, pan_delta, focal_point)` when 2 fingers move.
    pub fn update_finger(
        &mut self,
        id: PointerIdKey,
        pos: [f32; 2],
    ) -> Option<(f32, [f32; 2], [f32; 2])> {
        if self.finger_a.is_some_and(|(fid, _)| fid == id) {
            self.finger_a = Some((id, pos));
        } else if self.finger_b.is_some_and(|(fid, _)| fid == id) {
            self.finger_b = Some((id, pos));
        } else if self.finger_a.is_none() {
            self.finger_a = Some((id, pos));
        } else if self.finger_b.is_none() {
            self.finger_b = Some((id, pos));
            self.sync_baseline();
            return None;
        } else {
            return None;
        }

        let (Some((_, a)), Some((_, b))) = (self.finger_a, self.finger_b) else {
            return None;
        };
        let dist =
            fast_sqrtf((b[0] - a[0]) * (b[0] - a[0]) + (b[1] - a[1]) * (b[1] - a[1])).max(1.0);
        let centroid = [f32::midpoint(a[0], b[0]), f32::midpoint(a[1], b[1])];
        if self.last_distance <= 0.5 {
            self.last_distance = dist;
            self.last_centroid = centroid;
            return None;
        }
        let scale = (dist / self.last_distance).clamp(0.5, 2.0);
        let pan = [
            centroid[0] - self.last_centroid[0],
            centroid[1] - self.last_centroid[1],
        ];
        self.last_distance = dist;
        self.last_centroid = centroid;
        Some((scale, pan, centroid))
    }

    /// Removes a lifted/cancelled finger and resets baseline cleanly.
    pub fn release_finger(&mut self, id: PointerIdKey) {
        if self.finger_a.is_some_and(|(fid, _)| fid == id) {
            self.finger_a = self.finger_b.take();
            self.last_distance = 0.0;
        } else if self.finger_b.is_some_and(|(fid, _)| fid == id) {
            self.finger_b = None;
            self.last_distance = 0.0;
        }
    }

    fn sync_baseline(&mut self) {
        if let (Some((_, a)), Some((_, b))) = (self.finger_a, self.finger_b) {
            self.last_distance =
                fast_sqrtf((b[0] - a[0]) * (b[0] - a[0]) + (b[1] - a[1]) * (b[1] - a[1])).max(1.0);
            self.last_centroid = [f32::midpoint(a[0], b[0]), f32::midpoint(a[1], b[1])];
        }
    }
}

/// Interactive velocity-aware swipe-to-dismiss tracker for `BottomSheet`, `Drawer`, `Toast`, & back-edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwipeDismissState {
    /// Current displacement along dismiss axis (`>= 0.0`).
    pub offset_px: f32,
    /// Exponentially smoothed release velocity (`px/s`).
    pub velocity_px_per_sec: f32,
    /// Full travel distance in logical px.
    pub travel_px: f32,
    /// Fractional displacement threshold to commit dismiss (default `0.38`).
    pub dismiss_fraction: f32,
    /// Minimum fling velocity (`px/s`) to commit dismiss regardless of distance (default `480.0`).
    pub dismiss_velocity: f32,
}

impl SwipeDismissState {
    /// Creates a dismiss tracker for a sheet/drawer of extent `travel_px`.
    #[must_use]
    pub const fn new(travel_px: f32) -> Self {
        Self {
            offset_px: 0.0,
            velocity_px_per_sec: 0.0,
            travel_px: if travel_px.is_finite() && travel_px > 1.0 {
                travel_px
            } else {
                240.0
            },
            dismiss_fraction: 0.38,
            dismiss_velocity: 480.0,
        }
    }

    /// Normalized progress in `[0.0, 1.0]` for scrubbing visual slide/scrim fade 1:1 with finger.
    #[must_use]
    pub fn progress(&self) -> f32 {
        (self.offset_px / self.travel_px).clamp(0.0, 1.0)
    }

    /// Applies an incremental finger delta along the dismiss direction.
    pub fn drag(&mut self, delta_px: f32, dt_secs: f32) {
        if !delta_px.is_finite() {
            return;
        }
        self.offset_px = (self.offset_px + delta_px).clamp(0.0, self.travel_px * 1.15);
        if dt_secs.is_finite() && dt_secs > 1e-4 {
            let inst_v = delta_px / dt_secs;
            self.velocity_px_per_sec = self.velocity_px_per_sec * 0.6 + inst_v * 0.4;
        }
    }

    /// Evaluates on finger release whether the swipe should dismiss (`true`) or spring back (`false`).
    #[must_use]
    pub fn should_dismiss(&self) -> bool {
        self.progress() >= self.dismiss_fraction
            || self.velocity_px_per_sec >= self.dismiss_velocity
    }
}

/// 1D exponential kinetic fling + rubber-band overscroll integrator.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct KineticAxis {
    /// Current scroll offset in logical px.
    pub offset: f32,
    /// Current fling velocity in `px/s`.
    pub velocity: f32,
}

impl KineticAxis {
    /// Advances inertia and smooth edge snapback; returns `true` when offset changed.
    pub fn step(&mut self, dt_secs: f32, max_offset: f32, dragging: bool) -> bool {
        if dragging || !dt_secs.is_finite() || dt_secs <= 0.0 {
            return false;
        }
        let dt = dt_secs.min(0.05);
        let max_o = max_offset.max(0.0);
        let prev = self.offset;

        // Exponential decay friction (~5.5 / s).
        let decay = fast_exp_neg(5.5 * dt);
        self.offset += self.velocity * dt;
        self.velocity *= decay;
        if self.velocity.abs() < 2.0 {
            self.velocity = 0.0;
        }

        // Smooth frame-rate-independent snapback if overscrolled past [0, max_o].
        if self.offset < 0.0 {
            self.offset *= fast_exp_neg(18.0 * dt);
            self.velocity *= fast_exp_neg(42.0 * dt);
            if self.offset.abs() < 0.25 {
                self.offset = 0.0;
                self.velocity = 0.0;
            }
        } else if self.offset > max_o {
            let over = self.offset - max_o;
            let next_over = over * fast_exp_neg(18.0 * dt);
            self.offset = if next_over < 0.25 {
                self.velocity = 0.0;
                max_o
            } else {
                self.velocity *= fast_exp_neg(42.0 * dt);
                max_o + next_over
            };
        }

        (self.offset - prev).abs() > 1e-3
    }
}

/// Semantic platform-agnostic haptic feedback request emitted for mobile/gamepad sinks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HapticEvent {
    /// Subtle tick when crossing a discrete step, tab, or radial slice.
    Selection,
    /// Light tap on button/switch press.
    LightImpact,
    /// Tactile snap when a bipolar slider crosses center zero or a sheet hits a detent.
    DetentSnap,
    /// Positive completion confirmation.
    Success,
    /// Soft caution pulse.
    Warning,
    /// Strong rejection/validation error double-pulse.
    Error,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_slop_distinguishes_tap_vertical_scroll_and_pinch() {
        let mut t = ScrollSlopTracker::begin(PointerIdKey(1), [100.0, 100.0]);
        assert_eq!(t.update([102.0, 103.0], 0.05), GestureDecision::Pending);
        assert_eq!(t.finish(), GestureDecision::Tap);

        let mut s = ScrollSlopTracker::begin(PointerIdKey(2), [100.0, 100.0]);
        assert_eq!(
            s.update([101.0, 114.0], 0.02),
            GestureDecision::VerticalDrag
        );
        assert_eq!(s.finish(), GestureDecision::Pending);

        let mut pinch = PinchState::default();
        assert!(
            pinch
                .update_finger(PointerIdKey(1), [100.0, 100.0])
                .is_none()
        );
        assert!(
            pinch
                .update_finger(PointerIdKey(2), [200.0, 100.0])
                .is_none()
        );
        let (scale, _, _) = pinch
            .update_finger(PointerIdKey(2), [300.0, 100.0])
            .expect("pinch scale");
        assert!((scale - 2.0).abs() < 1e-4);
    }

    #[test]
    fn hit_slop_guarantees_48dp_touch_target() {
        let slop = HitSlop::ensure_min_target([24.0, 24.0], MIN_TOUCH_TARGET_PX);
        assert!((slop.left - 12.0).abs() < 1e-4);
        assert!(slop.contains_point([100.0, 100.0, 24.0, 24.0], [90.0, 90.0]));
    }
}
