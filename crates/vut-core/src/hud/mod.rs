//! Pure `#![no_std]` Game UI & HUD solvers, power-pacing policy, and RGBA SSIM visual comparator.
//!
//! Keeps thumbstick deadzone math, 3D-to-2D off-screen edge clamping, compass wrap-around,
//! delayed health damage trails, ability cooldown clocks, 7-segment VFD displays, and luminance
//! SSIM verification completely independent of Bevy or OS crates.

pub mod segment;

use alloc::string::String;

pub use segment::{
    SEG_A, SEG_B, SEG_C, SEG_D, SEG_DP, SEG_E, SEG_F, SEG_G, SegmentDisplaySpec,
    encode_seven_segment_ascii, encode_seven_segment_digit,
};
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
fn fast_atan2f(y: f32, x: f32) -> f32 {
    #[cfg(feature = "std")]
    {
        y.atan2(x)
    }
    #[cfg(not(feature = "std"))]
    {
        libm::atan2f(y, x)
    }
}

#[inline]
fn fast_sinf(x: f32) -> f32 {
    #[cfg(feature = "std")]
    {
        x.sin()
    }
    #[cfg(not(feature = "std"))]
    {
        libm::sinf(x)
    }
}

/// Configuration for a mobile touch [`ThumbstickSample`] solver.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ThumbstickConfig {
    /// Outer travel radius in logical pixels.
    pub radius_px: f32,
    /// Normalized radial deadzone in `0.0..0.9`.
    pub deadzone: f32,
}

impl Default for ThumbstickConfig {
    fn default() -> Self {
        Self {
            radius_px: 56.0,
            deadzone: 0.14,
        }
    }
}

/// Solved output of a virtual thumbstick gesture.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ThumbstickSample {
    /// Rescaled normalized axis `[-1.0, 1.0]` with Y-up game convention (`+y` = up).
    pub axis: [f32; 2],
    /// Visual knob displacement `[dx, dy]` in logical screen pixels (`+y` = down).
    pub knob_offset_px: [f32; 2],
    /// Rescaled radial magnitude in `0.0..=1.0`.
    pub magnitude: f32,
}

/// Solves a virtual thumbstick offset with circular clamping and smooth deadzone rescaling.
#[must_use]
pub fn solve_thumbstick_input(
    origin: [f32; 2],
    current: [f32; 2],
    config: ThumbstickConfig,
) -> ThumbstickSample {
    let radius = if config.radius_px.is_finite() {
        config.radius_px.max(1.0)
    } else {
        56.0
    };
    let deadzone = if config.deadzone.is_finite() {
        config.deadzone.clamp(0.0, 0.9)
    } else {
        0.0
    };
    let dx = current[0] - origin[0];
    let dy = current[1] - origin[1];
    let dist = fast_sqrtf(dx * dx + dy * dy);
    if !dist.is_finite() || dist <= 1e-5 {
        return ThumbstickSample::default();
    }
    let clamped_dist = dist.min(radius);
    let dir_x = dx / dist;
    let dir_y = dy / dist;
    let knob_offset_px = [dir_x * clamped_dist, dir_y * clamped_dist];
    let raw_mag = (clamped_dist / radius).clamp(0.0, 1.0);
    if raw_mag <= deadzone {
        return ThumbstickSample {
            axis: [0.0, 0.0],
            knob_offset_px,
            magnitude: 0.0,
        };
    }
    let rescaled = ((raw_mag - deadzone) / (1.0 - deadzone)).clamp(0.0, 1.0);
    ThumbstickSample {
        axis: [dir_x * rescaled, -dir_y * rescaled],
        knob_offset_px,
        magnitude: rescaled,
    }
}

/// Solved screen-space placement for a 3D world-space HUD waypoint / edge indicator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenMarkerSolution {
    /// Logical viewport `[x, y]` coordinates (origin top-left).
    pub screen_pos: [f32; 2],
    /// `true` when the target is in front of the camera and inside the safe viewport margin.
    pub in_bounds: bool,
    /// Rotation angle in radians (`0` = pointing right, `+pi/2` = down) toward off-screen targets.
    pub edge_angle_rad: f32,
}

/// Maximum safe viewport dimension used when sanitizing degenerate `+Inf` / huge viewport inputs.
const MAX_SAFE_VIEWPORT_PX: f32 = 65_536.0;

/// Projects normalized device coordinates (`ndc_x, ndc_y` in `-1..=1`, Y-up) and camera-front sign
/// onto logical viewport pixels, clamping off-screen or behind-camera targets to the viewport edge.
#[must_use]
pub fn solve_screen_edge_marker(
    ndc_x: f32,
    ndc_y: f32,
    behind_camera: bool,
    viewport_size: [f32; 2],
    edge_margin_px: f32,
) -> ScreenMarkerSolution {
    let vw = if viewport_size[0].is_finite() {
        viewport_size[0].clamp(2.0, MAX_SAFE_VIEWPORT_PX)
    } else {
        2.0
    };
    let vh = if viewport_size[1].is_finite() {
        viewport_size[1].clamp(2.0, MAX_SAFE_VIEWPORT_PX)
    } else {
        2.0
    };
    let cx = vw * 0.5;
    let cy = vh * 0.5;
    let max_margin = (vw.min(vh) * 0.45).max(0.0);
    let margin = if edge_margin_px.is_finite() {
        edge_margin_px.clamp(0.0, max_margin)
    } else {
        0.0
    };
    let half_w = (cx - margin).max(1.0);
    let half_h = (cy - margin).max(1.0);

    if !ndc_x.is_finite() || !ndc_y.is_finite() {
        return ScreenMarkerSolution {
            screen_pos: [cx.clamp(margin, vw - margin), margin],
            in_bounds: false,
            edge_angle_rad: -core::f32::consts::FRAC_PI_2,
        };
    }

    let safe_ndc_x = ndc_x.clamp(-1.0e6, 1.0e6);
    let safe_ndc_y = ndc_y.clamp(-1.0e6, 1.0e6);
    let mut sx = cx + safe_ndc_x * cx;
    let mut sy = cy - safe_ndc_y * cy;
    if behind_camera {
        sx = vw - sx;
        sy = vh - sy;
    }

    let dx = sx - cx;
    let dy = sy - cy;
    let in_bounds =
        !behind_camera && sx >= margin && sx <= vw - margin && sy >= margin && sy <= vh - margin;
    let edge_angle_rad = fast_atan2f(dy, dx);

    if in_bounds {
        return ScreenMarkerSolution {
            screen_pos: [sx, sy],
            in_bounds: true,
            edge_angle_rad,
        };
    }

    let scale_x = if dx.abs() > 1e-4 {
        half_w / dx.abs()
    } else {
        f32::INFINITY
    };
    let scale_y = if dy.abs() > 1e-4 {
        half_h / dy.abs()
    } else {
        f32::INFINITY
    };
    let factor = scale_x.min(scale_y);
    let (clamped_x, clamped_y) = if factor.is_finite() {
        (cx + dx * factor, cy + dy * factor)
    } else {
        (cx, margin)
    };
    ScreenMarkerSolution {
        screen_pos: [
            clamped_x.clamp(margin, vw - margin),
            clamped_y.clamp(margin, vh - margin),
        ],
        in_bounds: false,
        edge_angle_rad,
    }
}

/// Distance and viewport-feathering configuration for unobtrusive world-space proximity callouts.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ProximityCalloutConfig {
    /// Distance in meters within which distance opacity stays at `1.0`.
    pub inner_radius_m: f32,
    /// Outer distance in meters at and beyond which distance opacity reaches `0.0`.
    pub max_radius_m: f32,
    /// Minimum inset in logical pixels from viewport borders where callouts fully fade out.
    pub viewport_margin_px: f32,
    /// Soft screen-edge feather width in logical pixels inside `viewport_margin_px`.
    pub edge_feather_px: f32,
    /// Subtle perspective scale floor at `max_radius_m` (`0.5..=1.0`).
    pub min_scale: f32,
}

impl Default for ProximityCalloutConfig {
    fn default() -> Self {
        Self::new(2.4, 5.6)
    }
}

impl ProximityCalloutConfig {
    /// Creates a proximity callout configuration fading smoothly between `inner_radius_m` and `max_radius_m`.
    #[must_use]
    pub const fn new(inner_radius_m: f32, max_radius_m: f32) -> Self {
        let safe_inner = if inner_radius_m.is_finite() && inner_radius_m > 0.0 {
            inner_radius_m
        } else {
            0.0
        };
        let safe_max = if max_radius_m.is_finite() && max_radius_m > safe_inner + 0.05 {
            max_radius_m
        } else {
            safe_inner + 0.05
        };
        Self {
            inner_radius_m: safe_inner,
            max_radius_m: safe_max,
            viewport_margin_px: 32.0,
            edge_feather_px: 52.0,
            min_scale: 0.92,
        }
    }

    /// Overrides the viewport border margin and feather width in logical pixels.
    #[must_use]
    pub const fn with_margins(mut self, viewport_margin_px: f32, edge_feather_px: f32) -> Self {
        self.viewport_margin_px = if viewport_margin_px.is_finite() && viewport_margin_px >= 0.0 {
            viewport_margin_px
        } else {
            0.0
        };
        self.edge_feather_px = if edge_feather_px.is_finite() && edge_feather_px >= 1.0 {
            edge_feather_px
        } else {
            1.0
        };
        self
    }

    /// Sets the far-edge scale floor (`0.5..=1.0`).
    #[must_use]
    pub const fn with_min_scale(mut self, min_scale: f32) -> Self {
        self.min_scale = if min_scale.is_finite() {
            min_scale.clamp(0.5, 1.0)
        } else {
            0.92
        };
        self
    }
}

/// Solved 2D screen placement, distance-feathered opacity, and scale for a proximity callout.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ProximityCalloutSolution {
    /// Projected logical screen coordinate `[x, y]` (`+y` = down).
    pub screen_pos: [f32; 2],
    /// Combined distance and viewport-edge smoothstep opacity (`0.0..=1.0`).
    pub alpha: f32,
    /// Subtle perspective scale factor (`min_scale..=1.0`).
    pub scale: f32,
    /// `true` when the callout is in front of the camera and `alpha > 0.002`.
    pub visible: bool,
}

#[inline]
const fn hermite_smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let span = edge1 - edge0;
    if span.abs() <= 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / span).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Solves 3D-to-2D world proximity callout placement and opacity without clamping off-screen targets.
///
/// Targets behind the camera, beyond `config.max_radius_m`, or outside `config.viewport_margin_px`
/// cleanly resolve to `alpha = 0.0` (`visible = false`) rather than sticking to viewport borders.
#[must_use]
pub const fn solve_proximity_callout(
    ndc_x: f32,
    ndc_y: f32,
    behind_camera: bool,
    distance_m: f32,
    viewport_size: [f32; 2],
    config: ProximityCalloutConfig,
) -> ProximityCalloutSolution {
    if behind_camera
        || !ndc_x.is_finite()
        || !ndc_y.is_finite()
        || !distance_m.is_finite()
        || distance_m < 0.0
        || !viewport_size[0].is_finite()
        || !viewport_size[1].is_finite()
        || viewport_size[0] <= 1.0
        || viewport_size[1] <= 1.0
    {
        return ProximityCalloutSolution {
            screen_pos: [0.0, 0.0],
            alpha: 0.0,
            scale: 1.0,
            visible: false,
        };
    }

    let sanitized = ProximityCalloutConfig::new(config.inner_radius_m, config.max_radius_m)
        .with_margins(config.viewport_margin_px, config.edge_feather_px)
        .with_min_scale(config.min_scale);
    if distance_m >= sanitized.max_radius_m {
        return ProximityCalloutSolution {
            screen_pos: [0.0, 0.0],
            alpha: 0.0,
            scale: sanitized.min_scale,
            visible: false,
        };
    }

    let vw = viewport_size[0];
    let vh = viewport_size[1];
    let sx = (ndc_x * 0.5 + 0.5) * vw;
    let sy = (0.5 - ndc_y * 0.5) * vh;

    let dist_alpha =
        1.0 - hermite_smoothstep(sanitized.inner_radius_m, sanitized.max_radius_m, distance_m);
    let min_edge_dist = sx.min(vw - sx).min(sy.min(vh - sy));
    let edge_alpha = hermite_smoothstep(
        sanitized.viewport_margin_px,
        sanitized.viewport_margin_px + sanitized.edge_feather_px,
        min_edge_dist,
    );
    let alpha = (dist_alpha * edge_alpha).clamp(0.0, 1.0);
    let scale = sanitized.min_scale + (1.0 - sanitized.min_scale) * dist_alpha;

    ProximityCalloutSolution {
        screen_pos: [sx, sy],
        alpha,
        scale,
        visible: alpha > 0.002,
    }
}

/// Frame-rate-independent screen-coordinate damping eliminating sub-pixel projection shimmer while
/// snapping cleanly on initial reveal or large target jumps (`> 140 px`).
#[must_use]
pub const fn smooth_screen_anchor(
    previous: Option<[f32; 2]>,
    target: [f32; 2],
    dt_secs: f32,
    rate: f32,
) -> [f32; 2] {
    if !target[0].is_finite() || !target[1].is_finite() {
        return [0.0, 0.0];
    }
    let Some(prev) = previous else {
        return target;
    };
    if !prev[0].is_finite() || !prev[1].is_finite() {
        return target;
    }
    let dx = target[0] - prev[0];
    let dy = target[1] - prev[1];
    if dx * dx + dy * dy > 140.0 * 140.0 || !dt_secs.is_finite() || dt_secs <= 0.0 || rate <= 0.0 {
        return target;
    }
    let k = (rate * dt_secs.min(0.25)).max(0.0);
    let inv_decay = 1.0 + k + 0.48 * k * k + 0.235 * k * k * k;
    let blend = (1.0 - 1.0 / inv_decay).clamp(0.0, 1.0);
    [prev[0] + dx * blend, prev[1] + dy * blend]
}

/// Normalizes an angle in degrees into `[0.0, 360.0)`.
#[must_use]
pub fn normalize_degrees(deg: f32) -> f32 {
    if !deg.is_finite() {
        return 0.0;
    }
    let m = deg % 360.0;
    if m < 0.0 { m + 360.0 } else { m }
}

/// Shortest signed angular delta `target - heading` in `[-180.0, 180.0]`.
#[must_use]
pub fn shortest_angular_delta_deg(heading_deg: f32, target_deg: f32) -> f32 {
    let mut delta = normalize_degrees(target_deg) - normalize_degrees(heading_deg);
    if delta > 180.0 {
        delta -= 360.0;
    } else if delta < -180.0 {
        delta += 360.0;
    }
    delta
}

/// Maps a bearing delta onto horizontal compass strip pixels relative to the strip center.
#[must_use]
pub fn compass_offset_px(
    heading_deg: f32,
    target_deg: f32,
    strip_width_px: f32,
    fov_deg: f32,
) -> Option<f32> {
    if !strip_width_px.is_finite() || strip_width_px <= 0.0 || !fov_deg.is_finite() {
        return None;
    }
    let half_fov = fov_deg.clamp(10.0, 360.0) * 0.5;
    let delta = shortest_angular_delta_deg(heading_deg, target_deg);
    if delta.abs() > half_fov {
        return None;
    }
    Some((delta / half_fov) * (strip_width_px * 0.5))
}

/// Cardinal / intercardinal label for an 8-point compass bearing (`0` = `"N"`, `90` = `"E"`).
#[must_use]
pub fn cardinal_label(deg: f32) -> &'static str {
    let d = normalize_degrees(deg);
    if !(22.5..337.5).contains(&d) {
        "N"
    } else if d < 67.5 {
        "NE"
    } else if d < 112.5 {
        "E"
    } else if d < 157.5 {
        "SE"
    } else if d < 202.5 {
        "S"
    } else if d < 247.5 {
        "SW"
    } else if d < 292.5 {
        "W"
    } else {
        "NW"
    }
}

/// Delayed damage-trail and low-resource pulse solver for [`crate::hud`] `ResourceBar`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DamageTrailState {
    /// Current normalized fill `0.0..=1.0`.
    pub current: f32,
    /// Trailing ghost fill `0.0..=1.0` (never below `current`).
    pub trail: f32,
    /// Optional shield / overheal overlay `0.0..=1.0`.
    pub shield: f32,
    /// Seconds to hold the damage trail before draining.
    pub hold_secs: f32,
    /// Remaining hold timer in seconds.
    pub hold_remaining: f32,
    /// Drain speed in normalized units per second.
    pub drain_per_sec: f32,
    /// Threshold below which low-resource pulse activates.
    pub low_threshold: f32,
    /// Pulse phase clock in seconds.
    pub pulse_phase_secs: f32,
}

impl Default for DamageTrailState {
    fn default() -> Self {
        Self {
            current: 1.0,
            trail: 1.0,
            shield: 0.0,
            hold_secs: 0.35,
            hold_remaining: 0.0,
            drain_per_sec: 0.65,
            low_threshold: 0.25,
            pulse_phase_secs: 0.0,
        }
    }
}

impl DamageTrailState {
    /// Creates a new bar initialized to `fraction` (`0.0..=1.0`) and `shield`.
    #[must_use]
    pub fn new(fraction: f32, shield: f32) -> Self {
        let c = if fraction.is_finite() {
            fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let s = if shield.is_finite() {
            shield.clamp(0.0, 1.0)
        } else {
            0.0
        };
        Self {
            current: c,
            trail: c,
            shield: s,
            ..Self::default()
        }
    }

    /// Updates the target fill; healing snaps the trail immediately, damage starts the hold timer.
    pub fn set_current(&mut self, next: f32) {
        if !next.is_finite() {
            return;
        }
        let clamped = next.clamp(0.0, 1.0);
        if clamped < self.current - 1e-4 {
            self.hold_remaining = self.hold_secs;
        } else if clamped > self.trail {
            self.trail = clamped;
            self.hold_remaining = 0.0;
        }
        self.current = clamped;
    }

    /// Advances the damage trail and low-resource pulse; returns `true` while still animating.
    pub fn step(&mut self, dt_secs: f32, reduced_motion: bool) -> bool {
        let dt = if dt_secs.is_finite() && dt_secs > 0.0 {
            dt_secs.min(0.1)
        } else {
            0.0
        };
        let mut active = false;
        if self.trail > self.current + 1e-4 {
            active = true;
            if reduced_motion {
                self.trail = self.current;
                self.hold_remaining = 0.0;
            } else if self.hold_remaining > 0.0 {
                self.hold_remaining = (self.hold_remaining - dt).max(0.0);
            } else {
                self.trail = (self.trail - self.drain_per_sec * dt).max(self.current);
            }
        } else {
            self.trail = self.current;
        }

        if self.current <= self.low_threshold && self.current > 0.0 && !reduced_motion {
            self.pulse_phase_secs += dt;
            active = true;
        } else {
            self.pulse_phase_secs = 0.0;
        }
        active
    }

    /// Returns a `0.0..=1.0` low-resource pulse intensity (always `0.0` when `reduced_motion`).
    #[must_use]
    pub fn low_pulse_alpha(self, reduced_motion: bool) -> f32 {
        if reduced_motion
            || !self.current.is_finite()
            || !self.low_threshold.is_finite()
            || !self.pulse_phase_secs.is_finite()
            || self.current > self.low_threshold
            || self.current <= 0.0
        {
            return 0.0;
        }
        0.5 + 0.5 * fast_sinf(self.pulse_phase_secs * core::f32::consts::TAU * 1.8)
    }
}

/// Pure ability / skill cooldown tracker.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CooldownState {
    /// Total cooldown duration in seconds.
    pub duration_secs: f32,
    /// Remaining cooldown time in seconds (`0.0` = ready).
    pub remaining_secs: f32,
    /// Current available ability charges.
    pub charges: u8,
    /// Maximum ability charges (`1` for standard abilities).
    pub max_charges: u8,
    /// Brief ready-flash remaining timer in seconds.
    pub ready_flash_secs: f32,
}

impl Default for CooldownState {
    fn default() -> Self {
        Self {
            duration_secs: 5.0,
            remaining_secs: 0.0,
            charges: 1,
            max_charges: 1,
            ready_flash_secs: 0.0,
        }
    }
}

impl CooldownState {
    /// Creates an ability cooldown with `duration_secs` and `max_charges`.
    #[must_use]
    pub const fn new(duration_secs: f32, max_charges: u8) -> Self {
        let cap = if max_charges == 0 { 1 } else { max_charges };
        Self {
            duration_secs: if duration_secs.is_finite() && duration_secs > 0.0 {
                duration_secs
            } else {
                1.0
            },
            remaining_secs: 0.0,
            charges: cap,
            max_charges: cap,
            ready_flash_secs: 0.0,
        }
    }

    /// Fraction of cooldown remaining in `0.0..=1.0`.
    #[must_use]
    pub fn remaining_fraction(self) -> f32 {
        if !self.duration_secs.is_finite()
            || self.duration_secs <= 1e-4
            || !self.remaining_secs.is_finite()
        {
            return 0.0;
        }
        (self.remaining_secs / self.duration_secs).clamp(0.0, 1.0)
    }

    /// Consumes a charge and starts recharging if charges are available; returns `true` if fired.
    pub fn trigger(&mut self) -> bool {
        if self.charges == 0 {
            return false;
        }
        self.charges -= 1;
        if self.remaining_secs <= 0.0 {
            self.remaining_secs = self.duration_secs;
        }
        true
    }

    /// Advances timers by `dt_secs`; returns `true` while any timer is active.
    pub fn tick(&mut self, dt_secs: f32) -> bool {
        let dt = if dt_secs.is_finite() && dt_secs > 0.0 {
            dt_secs
        } else {
            0.0
        };
        if self.ready_flash_secs > 0.0 {
            self.ready_flash_secs = (self.ready_flash_secs - dt).max(0.0);
        }
        if self.charges < self.max_charges && self.remaining_secs > 0.0 {
            self.remaining_secs = (self.remaining_secs - dt).max(0.0);
            if self.remaining_secs <= 0.0 {
                self.charges = (self.charges + 1).min(self.max_charges);
                self.ready_flash_secs = 0.35;
                if self.charges < self.max_charges {
                    self.remaining_secs = self.duration_secs;
                }
            }
        }
        self.remaining_secs > 0.0 || self.ready_flash_secs > 0.0
    }

    /// Writes the formatted countdown string into `out` without allocating (`"3.4s"`, `"12s"`, or empty).
    ///
    /// # Errors
    /// Propagates any formatting error from `out`.
    pub fn write_countdown(self, out: &mut impl core::fmt::Write) -> core::fmt::Result {
        if !self.remaining_secs.is_finite() || self.remaining_secs <= 0.05 {
            Ok(())
        } else if self.remaining_secs < 10.0 {
            write!(out, "{:.1}s", self.remaining_secs)
        } else {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "remaining_secs is positive and clamped before integer display"
            )]
            let secs = (self.remaining_secs.min(9999.0) + 0.5) as u32;
            write!(out, "{secs}s")
        }
    }

    /// Formats remaining cooldown cleanly (`"3.4s"` under 10 s, `"12s"` at/above 10 s, `""` when ready).
    #[must_use]
    pub fn format_countdown(self) -> String {
        let mut out = String::new();
        if self.write_countdown(&mut out).is_err() {
            out.clear();
        }
        out
    }
}

/// Cross-platform frame-pacing and low-power redraw policy for hybrid / 2D / mobile apps.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum PowerPacingPolicy {
    /// Continuous full-rate rendering (60/120 Hz games and 3D viewports).
    Continuous,
    /// Reactive event-driven rendering that sleeps after `idle_timeout_secs` once animations settle.
    ReactiveLowPower {
        /// Seconds of inactivity before dropping to low-power wait mode.
        idle_timeout_secs: f32,
        /// Background polling interval in milliseconds when focused and idle.
        idle_wait_ms: u64,
        /// Unfocused polling interval in milliseconds.
        unfocused_wait_ms: u64,
    },
    /// Adaptive refresh rate scaling between active interaction (`active_hz`) and settled idle (`idle_hz`).
    AdaptiveRefresh {
        /// Target refresh rate during active input or animations (e.g. `60` or `120`).
        active_hz: u16,
        /// Target refresh rate when idle (e.g. `10` or `15`).
        idle_hz: u16,
        /// Seconds before stepping down to `idle_hz`.
        idle_timeout_secs: f32,
    },
    /// Strict zero-redraw event-driven policy: renders `settle_frames` after input, data,
    /// viewport/DPI/fold, theme, or visible backdrop invalidation, runs continuously strictly
    /// while a visible animation is active, uses exact timer sleeps for low-rate caret/clock
    /// blinks, and parks at `0 Hz` (`max_sleep_ms`) when completely idle.
    EventDriven {
        /// Post-change layout/composite settle frames before parking (`1..=8`, default `2`).
        settle_frames: u8,
        /// Maximum idle park interval in milliseconds (`u64::MAX` = indefinite `0 Hz` park).
        max_sleep_ms: u64,
    },
}

/// Diagnostic classification explaining why the frame pacer requested a redraw (or parked idle).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RedrawReason {
    /// Completely settled: zero pending input, data, animation, or backdrop changes (`0 Hz` sleep).
    #[default]
    Idle,
    /// Rendering final post-change layout/composite settle frame(s) before sleeping.
    Settling,
    /// User hardware input (pointer, touch, wheel, keyboard, IME, or gamepad).
    UserInput,
    /// Window resize, monitor DPI `scale_factor`, `UiScale`, foldable hinge/posture, or safe area.
    ViewportOrDpi,
    /// Reactive `Signal<T>`, `Bind` resource lens, or programmatic data invalidation.
    DataChanged,
    /// Theme switch/blend, `TextDirection`, or accessibility preference update.
    ThemeOrA11y,
    /// Visible spring, presence, keyframe, scroll inertia, spinner, shimmer, or vector animation.
    Animation,
    /// Only a low-rate periodic flip (focused caret or `1 Hz` clock colon) is active; the loop
    /// sleeps for `next_wake_ms` rather than spinning at full refresh rate.
    LowRateTimer {
        /// Milliseconds until the next discrete visual flip.
        next_wake_ms: u64,
    },
    /// Underlying scene or host layer redrew beneath a visible translucent/glass UI surface.
    SeeThroughBackdrop,
    /// Explicit `KeepAwake` entity or `PowerPacingPolicy::Continuous`.
    KeepAwake,
}

impl Default for PowerPacingPolicy {
    fn default() -> Self {
        Self::ReactiveLowPower {
            idle_timeout_secs: 2.0,
            idle_wait_ms: 100,
            unfocused_wait_ms: 1000,
        }
    }
}

impl PowerPacingPolicy {
    /// Strict zero-redraw event-driven policy (`0 Hz` idle, immediate wake on input/data/resize/backdrop).
    #[must_use]
    pub const fn event_driven() -> Self {
        Self::EventDriven {
            settle_frames: 2,
            max_sleep_ms: 60_000,
        }
    }

    /// Aggressive battery-saving reactive policy for mobile and laptop apps:
    /// sleeps after `0.6 s` of inactivity (`250 ms` focused wait, `1 s` unfocused).
    #[must_use]
    pub const fn battery_saver() -> Self {
        Self::ReactiveLowPower {
            idle_timeout_secs: 0.6,
            idle_wait_ms: 250,
            unfocused_wait_ms: 1000,
        }
    }
}

/// Result of an 8×8 windowed luminance SSIM & channel-delta visual regression comparison.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SsimResult {
    /// Mean Structural Similarity Index across all 8×8 luminance tiles (`1.0` = identical).
    pub ssim: f64,
    /// Maximum absolute per-channel byte delta (`0..=255`).
    pub max_channel_delta: u8,
    /// Root-mean-square error across RGB channels (`0.0..=255.0`).
    pub rmse: f64,
    /// Number of 8×8 blocks evaluated.
    pub block_count: usize,
}

impl SsimResult {
    /// Returns `true` when SSIM meets or exceeds `min_ssim` and max delta is within tolerance.
    #[must_use]
    pub fn passes(self, min_ssim: f64, max_allowed_delta: u8) -> bool {
        self.ssim >= min_ssim && self.max_channel_delta <= max_allowed_delta
    }
}

fn rgb_luma(r: u8, g: u8, b: u8) -> f64 {
    0.299 * f64::from(r) + 0.587 * f64::from(g) + 0.114 * f64::from(b)
}

// 8x8 windowed luminance SSIM (Wang et al. 2004 constants for L=255).
const SSIM_C1: f64 = 6.5025; // (0.01 * 255)^2
const SSIM_C2: f64 = 58.5225; // (0.03 * 255)^2
const SSIM_BLOCK_STEP: usize = 8;

fn compute_ssim_block(
    width: usize,
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
    a: &[u8],
    b: &[u8],
) -> Option<f64> {
    let mut sum_a = 0.0_f64;
    let mut sum_b = 0.0_f64;
    let mut sq_a = 0.0_f64;
    let mut sq_b = 0.0_f64;
    let mut cross_ab = 0.0_f64;
    let mut count = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let base = (y * width + x) * 4;
            let Some(&[ra, ga, ba, _]) = a.get(base..base + 4) else {
                return None;
            };
            let Some(&[rb, gb, bb, _]) = b.get(base..base + 4) else {
                return None;
            };
            let luma_a = rgb_luma(ra, ga, ba);
            let luma_b = rgb_luma(rb, gb, bb);
            sum_a += luma_a;
            sum_b += luma_b;
            sq_a += luma_a * luma_a;
            sq_b += luma_b * luma_b;
            cross_ab += luma_a * luma_b;
            count += 1;
        }
    }
    if count == 0 {
        return None;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "Block pixel count <= 64, exact in f64"
    )]
    let nf = count as f64;
    let mean_a = sum_a / nf;
    let mean_b = sum_b / nf;
    let var_a = (sq_a / nf - mean_a * mean_a).max(0.0);
    let var_b = (sq_b / nf - mean_b * mean_b).max(0.0);
    let cov_ab = cross_ab / nf - mean_a * mean_b;
    let num = (2.0 * mean_a * mean_b + SSIM_C1) * (2.0 * cov_ab + SSIM_C2);
    let den = (mean_a * mean_a + mean_b * mean_b + SSIM_C1) * (var_a + var_b + SSIM_C2);
    Some(if den > 1e-12 { num / den } else { 1.0 })
}

/// Computes pure `#![no_std]` windowed 8×8 luminance SSIM, RMSE, and max channel delta between
/// two equal-sized tightly packed RGBA8 image buffers.
#[must_use]
pub fn compute_rgba_ssim(width: usize, height: usize, a: &[u8], b: &[u8]) -> Option<SsimResult> {
    let expected = width.checked_mul(height)?.checked_mul(4)?;
    if expected == 0 || a.len() != expected || b.len() != expected {
        return None;
    }

    let mut max_delta: u8 = 0;
    let mut sq_err_sum: f64 = 0.0;
    let pixel_count = width * height;
    for (&[ra, ga, ba, _], &[rb, gb, bb, _]) in a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0.iter())
        .take(pixel_count)
    {
        for (va, vb) in [(ra, rb), (ga, gb), (ba, bb)] {
            let diff = va.abs_diff(vb);
            if diff > max_delta {
                max_delta = diff;
            }
            let df = f64::from(diff);
            sq_err_sum += df * df;
        }
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "Pixel count * 3 fits cleanly in f64 mantissa for UI framebuffers"
    )]
    let mse = sq_err_sum / ((pixel_count * 3) as f64);
    let rmse = sqrt_f64(mse);

    let mut ssim_sum = 0.0_f64;
    let mut block_count = 0usize;

    let mut y0 = 0usize;
    while y0 < height {
        let y1 = (y0 + SSIM_BLOCK_STEP).min(height);
        let mut x0 = 0usize;
        while x0 < width {
            let x1 = (x0 + SSIM_BLOCK_STEP).min(width);
            if let Some(tile) = compute_ssim_block(width, x0, x1, y0, y1, a, b) {
                ssim_sum += tile;
                block_count += 1;
            }
            x0 += SSIM_BLOCK_STEP;
        }
        y0 += SSIM_BLOCK_STEP;
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "Block count fits cleanly in f64 mantissa"
    )]
    let ssim = if block_count > 0 {
        ssim_sum / (block_count as f64)
    } else {
        1.0
    };

    Some(SsimResult {
        ssim,
        max_channel_delta: max_delta,
        rmse,
        block_count,
    })
}

#[inline]
fn sqrt_f64(x: f64) -> f64 {
    #[cfg(feature = "std")]
    {
        x.sqrt()
    }
    #[cfg(not(feature = "std"))]
    {
        libm::sqrt(x)
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    #[test]
    fn thumbstick_deadzone_and_circular_clamp_work() {
        let cfg = ThumbstickConfig {
            radius_px: 50.0,
            deadzone: 0.2,
        };
        // Inside deadzone -> zero axis
        let inside = solve_thumbstick_input([100.0, 100.0], [105.0, 100.0], cfg);
        assert!(inside.magnitude <= f32::EPSILON);
        assert!(inside.axis[0].abs() <= f32::EPSILON);
        // Far above -> clamped to +Y game axis = 1.0
        let up = solve_thumbstick_input([100.0, 100.0], [100.0, 0.0], cfg);
        assert!((up.axis[1] - 1.0).abs() < 1e-4);
        assert!((up.knob_offset_px[1] + 50.0).abs() < 1e-4);
    }

    #[test]
    fn screen_edge_marker_clamps_offscreen_and_behind_camera() {
        let inside = solve_screen_edge_marker(0.0, 0.0, false, [1000.0, 600.0], 32.0);
        assert!(inside.in_bounds);
        assert!((inside.screen_pos[0] - 500.0).abs() < 1e-3);

        let off_right = solve_screen_edge_marker(2.5, 0.0, false, [1000.0, 600.0], 32.0);
        assert!(!off_right.in_bounds);
        assert!((off_right.screen_pos[0] - 968.0).abs() < 1e-3);

        let behind = solve_screen_edge_marker(0.2, 0.0, true, [1000.0, 600.0], 32.0);
        assert!(!behind.in_bounds);
        assert!(behind.screen_pos[0] <= 32.1);
    }

    #[test]
    fn compass_wrap_and_damage_trail_and_cooldown_behave_cleanly() {
        assert!((shortest_angular_delta_deg(355.0, 5.0) - 10.0).abs() < 1e-4);
        assert_eq!(cardinal_label(358.0), "N");
        assert_eq!(cardinal_label(90.0), "E");

        let mut hp = DamageTrailState::new(1.0, 0.25);
        hp.set_current(0.4);
        assert!(hp.step(0.1, false));
        assert!((hp.trail - 1.0).abs() < 1e-4); // still holding
        let mut still_active = true;
        for _ in 0..20 {
            still_active = hp.step(0.1, false);
        }
        assert!(!still_active);
        assert!((hp.trail - 0.4).abs() < 1e-3);

        let mut cd = CooldownState::new(4.0, 2);
        assert!(cd.trigger());
        assert_eq!(cd.charges, 1);
        assert_eq!(cd.format_countdown(), "4.0s");
        assert!(cd.tick(4.0)); // ready flash active
        assert_eq!(cd.charges, 2);
    }

    #[test]
    fn rgba_ssim_detects_identity_and_regression() {
        let a = vec![120u8; 16 * 16 * 4];
        let mut b = a.clone();
        let exact = compute_rgba_ssim(16, 16, &a, &b).unwrap_or(SsimResult {
            ssim: 0.0,
            max_channel_delta: 255,
            rmse: 255.0,
            block_count: 0,
        });
        assert!(exact.passes(0.9999, 0));

        for chunk in b.as_chunks_mut::<4>().0.iter_mut().take(64) {
            chunk[0] = 250;
            chunk[1] = 20;
            chunk[2] = 20;
        }
        let changed = compute_rgba_ssim(16, 16, &a, &b).unwrap_or(SsimResult {
            ssim: 1.0,
            max_channel_delta: 0,
            rmse: 0.0,
            block_count: 0,
        });
        assert!(changed.ssim < 0.98);
        assert_eq!(changed.max_channel_delta, 130);
    }

    #[test]
    fn proximity_callout_fades_with_distance_and_culls_offscreen_without_clamping() {
        let cfg = ProximityCalloutConfig::new(2.0, 6.0).with_margins(32.0, 48.0);
        // Close and centered -> full alpha & scale
        let close = solve_proximity_callout(0.0, 0.0, false, 1.5, [1280.0, 720.0], cfg);
        assert!(close.visible);
        assert!((close.alpha - 1.0).abs() < 1e-4);
        assert!((close.scale - 1.0).abs() < 1e-4);
        assert!((close.screen_pos[0] - 640.0).abs() < 1e-3);
        assert!((close.screen_pos[1] - 360.0).abs() < 1e-3);

        // Mid-range -> intermediate smoothstep alpha
        let mid = solve_proximity_callout(0.0, 0.0, false, 4.0, [1280.0, 720.0], cfg);
        assert!(mid.visible);
        assert!((mid.alpha - 0.5).abs() < 1e-3);
        assert!(mid.scale > 0.92 && mid.scale < 1.0);

        // Out of range -> hidden
        let far = solve_proximity_callout(0.0, 0.0, false, 6.1, [1280.0, 720.0], cfg);
        assert!(!far.visible);
        assert!(far.alpha <= f32::EPSILON);

        // Behind camera or off-screen -> hidden (never clamped to edge)
        let behind = solve_proximity_callout(0.0, 0.0, true, 1.5, [1280.0, 720.0], cfg);
        assert!(!behind.visible);
        let off_edge = solve_proximity_callout(1.2, 0.0, false, 1.5, [1280.0, 720.0], cfg);
        assert!(!off_edge.visible);

        // Screen anchor smoothing damps micro-jitter and snaps on large jumps
        let damped = smooth_screen_anchor(Some([640.0, 360.0]), [644.0, 360.0], 1.0 / 60.0, 18.0);
        assert!(damped[0] > 640.0 && damped[0] < 644.0);
        let snapped = smooth_screen_anchor(Some([100.0, 100.0]), [500.0, 300.0], 1.0 / 60.0, 18.0);
        assert!((snapped[0] - 500.0).abs() < 1e-4);
    }

    #[test]
    fn non_finite_hud_inputs_do_not_panic_or_poison_outputs() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let m1 = solve_screen_edge_marker(bad, 0.0, false, [1000.0, 600.0], 32.0);
            assert!(m1.screen_pos[0].is_finite() && m1.screen_pos[1].is_finite());
            assert!(!m1.in_bounds);

            let m2 = solve_screen_edge_marker(0.5, -0.5, false, [bad, bad], bad);
            assert!(m2.screen_pos[0].is_finite() && m2.screen_pos[1].is_finite());

            let ts = solve_thumbstick_input(
                [0.0, 0.0],
                [10.0, 10.0],
                ThumbstickConfig {
                    radius_px: bad,
                    deadzone: bad,
                },
            );
            assert!(ts.axis[0].is_finite() && ts.axis[1].is_finite() && ts.magnitude.is_finite());

            assert!(compass_offset_px(0.0, 10.0, bad, 90.0).is_none());
            assert!(compass_offset_px(0.0, 10.0, 200.0, bad).is_none());

            let mut hp = DamageTrailState::new(bad, bad);
            assert!(hp.current.is_finite() && hp.trail.is_finite() && hp.shield.is_finite());
            hp.set_current(0.8);
            hp.set_current(bad);
            assert!((hp.current - 0.8).abs() < 1e-5);
            hp.current = bad;
            hp.pulse_phase_secs = bad;
            assert!(hp.low_pulse_alpha(false).is_finite());

            let mut cd = CooldownState::new(bad, 1);
            assert!(cd.trigger());
            assert!(cd.remaining_fraction().is_finite());
            cd.duration_secs = bad;
            cd.remaining_secs = bad;
            assert!(cd.remaining_fraction().is_finite());
        }
    }
}
