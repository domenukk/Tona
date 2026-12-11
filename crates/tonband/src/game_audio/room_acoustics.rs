//! Geometric multi-portal UTD diffraction, warped-DoA stereo panning, and Single-Winner Proximity
//! Dominance spatial mixing (`#![no_std]` + `alloc`, zero steady-state heap allocations).
//!
//! Provides engine-agnostic room/portal acoustics paired with [`SpatialPosition3D`]:
//! - Multi-portal shortest-path / lowest-loss UTD diffraction attenuation, frequency-dependent
//!   low-pass cutoff (`18 kHz -> 900 Hz`), propagation delay, and warped Direction-of-Arrival
//! - Listener-yaw stereo panning with near-field collapse prevention (`compute_warped_stereo_pan`)
//! - [`ProximityDominanceMixer`]: `O(1)` bitmask-accelerated `dt`-invariant gain slew mixer ranking
//!   spatial emitters into primary (`0 dB`), secondary (`-6 dB`), and culled tiers with inverse-distance
//!   attenuation, exterior enclosure ducking, constant-power stereo pan, and radial Doppler pitch.

use alloc::vec::Vec;
use core::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_4, PI};

use crate::{
    dsp::spatial_acoustics::{SPEED_OF_SOUND_MPS, SpatialPosition3D},
    fast_math::{exp2_exact_f32, fast_exp, log2_exact_f32, sincos_exact_f32},
};

/// Clear unobstructed low-pass cutoff in Hz (`18 kHz`).
pub const CLEAR_DIFFRACTION_LOWPASS_HZ: f32 = 18_000.0;

/// Minimum deep-shadow UTD diffraction low-pass cutoff in Hz (`900 Hz`).
pub const MIN_DIFFRACTION_LOWPASS_HZ: f32 = 900.0;

/// Maximum solid-wall multi-layer attenuation floor in decibels (`-18 dB`).
pub const MAX_WALL_OCCLUSION_DB: f32 = -18.0;

/// Reference pedestrian doorway aperture area in square meters (`2.2 m^2`).
const PEDESTRIAN_PORTAL_REF_AREA_SQM: f32 = 2.2;

/// Log2 ratio `log2(18_000 / 900)` = `log2(20.0)`.
const LOG2_LOWPASS_RATIO: f32 = 4.321_928;

/// Oblique wall-thickness jamb clearance margin in meters.
const PORTAL_JAMB_MARGIN_M: f32 = 0.85;

/// Maximum fraction of a portal span consumed by jamb margin per side.
const PORTAL_JAMB_MAX_SPAN_FRACTION: f32 = 0.25;

/// Near-field stereo width ramp distance in meters preventing head-pass L/R snaps.
const WARPED_PAN_NEAR_FIELD_M: f32 = 1.5;

/// Default primary proximity tier gain in decibels (`0 dB`).
pub const DEFAULT_PROXIMITY_PRIMARY_DB: f32 = 0.0;

/// Default secondary proximity tier gain in decibels (`-6 dB`).
pub const DEFAULT_PROXIMITY_SECONDARY_DB: f32 = -6.0;

/// Default `dt`-invariant exponential gain slew time constant in seconds (`120 ms`).
pub const DEFAULT_PROXIMITY_SLEW_TAU_SECS: f32 = 0.12;

/// Default reference distance in meters (`<= 10 m` incurs `0 dB` distance loss).
pub const DEFAULT_PROXIMITY_REF_DISTANCE_M: f32 = 10.0;

/// Default maximum spatial audibility radius in meters.
pub const DEFAULT_PROXIMITY_MAX_RADIUS_M: f32 = 120.0;

/// Lower clamp bound for radial Doppler pitch ratio.
pub const DOPPLER_PITCH_MIN: f32 = 0.55;

/// Upper clamp bound for radial Doppler pitch ratio.
pub const DOPPLER_PITCH_MAX: f32 = 1.85;

const DOPPLER_MAX_RADIAL_SPEED_MPS: f32 = SPEED_OF_SOUND_MPS * 0.65;
const MIN_REF_DISTANCE_M: f32 = 0.25;
const FAST_SLEW_SLOTS: usize = 64;
const SLEW_PRUNE_EPSILON: f32 = 1.0e-4;
const DB_TO_LOG2_SCALE: f32 = 0.166_096_4;
const LOG2_TO_DB_SCALE: f32 = 6.020_6;
const MAX_SAFE_GAIN_DB: f32 = 24.0;
const MUTE_FLOOR_DB: f32 = -120.0;

#[inline]
#[must_use]
const fn sanitize_finite_zero(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

#[inline]
#[must_use]
const fn sanitize_clamp(x: f32, fallback: f32, lo: f32, hi: f32) -> f32 {
    if x.is_finite() {
        x.clamp(lo, hi)
    } else {
        fallback.clamp(lo, hi)
    }
}

#[inline]
#[must_use]
const fn vec3_is_finite(v: SpatialPosition3D) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

#[inline]
#[must_use]
fn vec3_sub(a: SpatialPosition3D, b: SpatialPosition3D) -> SpatialPosition3D {
    SpatialPosition3D::new(a.x - b.x, a.y - b.y, a.z - b.z)
}

#[inline]
#[must_use]
fn vec3_add(a: SpatialPosition3D, b: SpatialPosition3D) -> SpatialPosition3D {
    SpatialPosition3D::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

#[inline]
#[must_use]
fn vec3_scale(v: SpatialPosition3D, s: f32) -> SpatialPosition3D {
    SpatialPosition3D::new(v.x * s, v.y * s, v.z * s)
}

#[inline]
#[must_use]
fn vec3_dot(a: SpatialPosition3D, b: SpatialPosition3D) -> f32 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

#[inline]
#[must_use]
fn vec3_cross(a: SpatialPosition3D, b: SpatialPosition3D) -> SpatialPosition3D {
    SpatialPosition3D::new(
        a.y * b.z - a.z * b.y,
        a.z * b.x - a.x * b.z,
        a.x * b.y - a.y * b.x,
    )
}

#[inline]
#[must_use]
fn vec3_len_sq(v: SpatialPosition3D) -> f32 {
    vec3_dot(v, v)
}

#[inline]
#[must_use]
fn vec3_normalize_or_zero(v: SpatialPosition3D) -> SpatialPosition3D {
    let len_sq = vec3_len_sq(v);
    if len_sq.is_finite() && len_sq > 1.0e-12 {
        vec3_scale(v, libm::sqrtf(len_sq).recip())
    } else {
        SpatialPosition3D::new(0.0, 0.0, 0.0)
    }
}

#[inline]
#[must_use]
fn safe_exp2(x: f32) -> f32 {
    if !x.is_finite() || x < -126.0 {
        return 0.0;
    }
    if x >= 128.0 {
        return f32::MAX;
    }
    exp2_exact_f32(x).min(f32::MAX)
}

#[inline]
#[must_use]
fn safe_exp_neg(x: f32) -> f32 {
    if !x.is_finite() || x <= 0.0 {
        return 1.0;
    }
    if x >= 87.0 {
        return 0.0;
    }
    fast_exp(-x).clamp(0.0, 1.0)
}

#[inline]
#[must_use]
fn db_to_linear_clamped(db: f32) -> f32 {
    if !db.is_finite() || db <= MUTE_FLOOR_DB {
        return 0.0;
    }
    if db == 0.0 {
        return 1.0;
    }
    safe_exp2(db.min(MAX_SAFE_GAIN_DB) * DB_TO_LOG2_SCALE)
}

#[inline]
#[must_use]
fn linear_to_db_clamped(linear: f32) -> f32 {
    if !linear.is_finite() || linear <= 0.0 {
        return f32::NEG_INFINITY;
    }
    if linear < f32::MIN_POSITIVE {
        return (20.0 * libm::log10(f64::from(linear))) as f32;
    }
    (log2_exact_f32(linear) * LOG2_TO_DB_SCALE).min(MAX_SAFE_GAIN_DB)
}

#[inline]
#[must_use]
fn constant_power_pan(pan: f32) -> (f32, f32) {
    let safe_pan = sanitize_clamp(pan, 0.0, -1.0, 1.0);
    let (sin_t, cos_t) = sincos_exact_f32(safe_pan * FRAC_PI_4);
    let left = (FRAC_1_SQRT_2 * (cos_t - sin_t)).clamp(0.0, 1.0);
    let right = (FRAC_1_SQRT_2 * (cos_t + sin_t)).clamp(0.0, 1.0);
    (left, right)
}

/// Classification of the winning acoustic propagation path between emitter and listener.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AcousticPropagationKind {
    /// Unobstructed direct line-of-sight path (`0 dB`, `18 kHz`).
    #[default]
    Direct,
    /// Sound diffracted through an open architectural doorway or bay portal.
    PortalDiffraction,
    /// Sound diffracted around an outdoor building corner or wall edge.
    EdgeDiffraction,
    /// Pure solid-wall transmission with no clearer open portal or corner path.
    TransmissionOnly,
}

/// Rectangular architectural opening (doorway, archway, vehicle bay) used for portal diffraction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AcousticPortal {
    /// World-space center of the clear portal opening (`m`).
    pub center: SpatialPosition3D,
    /// Outward-pointing unit normal of the portal plane.
    pub outward_normal: SpatialPosition3D,
    /// Clear horizontal opening width (`m`).
    pub clear_width_m: f32,
    /// Clear vertical opening height (`m`).
    pub clear_height_m: f32,
}

/// Evaluated single diffracted propagation path through an open portal or around a corner edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiffractionPathResult {
    /// World-space diffracting waypoint (portal opening anchor or unobstructed corner edge).
    pub waypoint: SpatialPosition3D,
    /// Unit Direction-of-Arrival vector pointing from listener toward `waypoint`.
    pub warped_doa: SpatialPosition3D,
    /// Piecewise diffracted path length `|E - P| + |P - L|` in meters.
    pub diffracted_path_length_m: f32,
    /// Total acoustic diffraction bending angle `theta_rad` in `[0.0, PI]` (`0` = straight).
    pub diffraction_angle_rad: f32,
    /// UTD frequency-weighted diffraction attenuation in decibels (`[-18.0, 0.0]`).
    pub diffraction_db: f32,
    /// Smooth frequency-dependent low-pass cutoff in Hz (`[900.0, 18_000.0]`).
    pub lowpass_cutoff_hz: f32,
    /// Acoustic propagation delay along the diffracted path (`diffracted_path_length_m / 343.0`, s).
    pub path_delay_secs: f32,
    /// Number of path legs (`0..=2`) obstructed by secondary solid geometry.
    pub blocked_legs: u8,
}

/// Computes strictly monotonic log-frequency UTD diffraction low-pass cutoff in Hz
/// (`18,000 Hz` at `0 rad` straight path down to `900 Hz` at `PI rad` deep hairpin shadow).
#[must_use]
pub fn compute_diffraction_lowpass_hz(angle_rad: f32, detour_ratio: f32) -> f32 {
    let safe_angle = sanitize_clamp(angle_rad, 0.0, 0.0, PI);
    let angle_norm = safe_angle / PI;
    let detour_excess = sanitize_clamp(detour_ratio - 1.0, 0.0, 0.0, 4.0) * 0.05;
    let severity = (libm::powf(angle_norm, 0.85) * 0.86 + detour_excess).clamp(0.0, 1.0);
    (CLEAR_DIFFRACTION_LOWPASS_HZ * safe_exp2(-LOG2_LOWPASS_RATIO * severity))
        .clamp(MIN_DIFFRACTION_LOWPASS_HZ, CLEAR_DIFFRACTION_LOWPASS_HZ)
}

/// Combines architectural interior attenuation (`<= 0 dB`), wall/diffraction low-pass cutoff Hz,
/// and secondary enclosure/cabin attenuation (`<= 0 dB`) into a single live low-pass cutoff Hz.
#[must_use]
pub fn combine_occlusion_lowpass_hz(
    interior_db: f32,
    wall_lowpass_hz: f32,
    enclosure_db: f32,
) -> f32 {
    let wall_lp = sanitize_clamp(
        wall_lowpass_hz,
        CLEAR_DIFFRACTION_LOWPASS_HZ,
        MIN_DIFFRACTION_LOWPASS_HZ,
        CLEAR_DIFFRACTION_LOWPASS_HZ,
    );
    let safe_int = sanitize_clamp(interior_db, 0.0, MAX_WALL_OCCLUSION_DB, 0.0);
    let safe_enc = sanitize_clamp(enclosure_db, 0.0, -20.0, 0.0);
    let worst_db = safe_int.min(safe_enc);
    if worst_db >= -1.0e-3 {
        return wall_lp;
    }
    let norm = (worst_db / -20.0).clamp(0.0, 1.0);
    let enclosure_lp = (CLEAR_DIFFRACTION_LOWPASS_HZ * safe_exp2(-LOG2_LOWPASS_RATIO * norm))
        .clamp(MIN_DIFFRACTION_LOWPASS_HZ, CLEAR_DIFFRACTION_LOWPASS_HZ);
    wall_lp.min(enclosure_lp)
}

/// Converts a world-space Direction-of-Arrival vector (`warped_doa`) into listener-local stereo
/// pan in `[-1.0, 1.0]` (`-1.0` = full left, `+1.0` = full right, `yaw = 0` faces `-Z`, right `+X`).
#[must_use]
pub fn compute_warped_stereo_pan(
    warped_doa: SpatialPosition3D,
    listener_yaw_rad: f32,
    distance_m: f32,
) -> f32 {
    if !vec3_is_finite(warped_doa) || vec3_len_sq(warped_doa) <= 1.0e-8 {
        return 0.0;
    }
    let unit_doa = vec3_normalize_or_zero(warped_doa);
    let (sin_y, cos_y) = sincos_exact_f32(sanitize_finite_zero(listener_yaw_rad));
    let right_x = cos_y;
    let right_z = -sin_y;
    let raw_pan = (unit_doa.x * right_x + unit_doa.z * right_z).clamp(-1.0, 1.0);
    let safe_dist = if distance_m.is_finite() {
        distance_m.max(0.0)
    } else {
        WARPED_PAN_NEAR_FIELD_M
    };
    let near_width = (safe_dist * (1.0 / WARPED_PAN_NEAR_FIELD_M)).clamp(0.0, 1.0);
    (raw_pan * near_width).clamp(-1.0, 1.0)
}

/// Computes the shortest-path jamb-cleared anchor point inside a rectangular [`AcousticPortal`].
///
/// Uses the exact ray-plane intersection for opposite-side paths and the mirrored-emitter
/// reflection intersection for same-side paths, clamped to the jamb-cleared aperture.
#[must_use]
pub fn clamped_portal_anchor(
    portal: &AcousticPortal,
    listener_pos: SpatialPosition3D,
    emitter_pos: SpatialPosition3D,
) -> SpatialPosition3D {
    if !vec3_is_finite(portal.center) {
        return SpatialPosition3D::new(0.0, 0.0, 0.0);
    }
    if !vec3_is_finite(listener_pos)
        || !vec3_is_finite(emitter_pos)
        || !portal.clear_width_m.is_finite()
        || !portal.clear_height_m.is_finite()
        || portal.clear_width_m <= 0.0
        || portal.clear_height_m <= 0.0
        || !vec3_is_finite(portal.outward_normal)
        || vec3_len_sq(portal.outward_normal) <= 1.0e-8
    {
        return portal.center;
    }
    let normal = vec3_normalize_or_zero(portal.outward_normal);
    let ref_up = if normal.y.abs() < 0.92 {
        SpatialPosition3D::new(0.0, 1.0, 0.0)
    } else {
        SpatialPosition3D::new(1.0, 0.0, 0.0)
    };
    let tangent_u = vec3_normalize_or_zero(vec3_cross(ref_up, normal));
    let tangent_v = vec3_normalize_or_zero(vec3_cross(normal, tangent_u));
    if vec3_len_sq(tangent_u) <= 1.0e-6 || vec3_len_sq(tangent_v) <= 1.0e-6 {
        return portal.center;
    }
    let margin_w = PORTAL_JAMB_MARGIN_M.min(portal.clear_width_m * PORTAL_JAMB_MAX_SPAN_FRACTION);
    let margin_h = PORTAL_JAMB_MARGIN_M.min(portal.clear_height_m * PORTAL_JAMB_MAX_SPAN_FRACTION);
    let half_w = (portal.clear_width_m * 0.5 - margin_w).max(0.0);
    let half_h = (portal.clear_height_m * 0.5 - margin_h).max(0.0);

    let rel_l = vec3_sub(listener_pos, portal.center);
    let rel_e = vec3_sub(emitter_pos, portal.center);
    let dist_l = vec3_dot(rel_l, normal).abs();
    let dist_e = vec3_dot(rel_e, normal).abs();
    let dist_sum = dist_l + dist_e;
    let t = if dist_sum > 1.0e-6 {
        (dist_l / dist_sum).clamp(0.0, 1.0)
    } else {
        0.5
    };
    let target = SpatialPosition3D::new(
        rel_l.x + (rel_e.x - rel_l.x) * t,
        rel_l.y + (rel_e.y - rel_l.y) * t,
        rel_l.z + (rel_e.z - rel_l.z) * t,
    );
    let u = vec3_dot(target, tangent_u).clamp(-half_w, half_w);
    let v = vec3_dot(target, tangent_v).clamp(-half_h, half_h);
    vec3_add(
        portal.center,
        vec3_add(vec3_scale(tangent_u, u), vec3_scale(tangent_v, v)),
    )
}

/// Scores a single diffracting waypoint between `listener_pos` and `emitter_pos` using UTD bending
/// angle, detour path ratio, aperture area bonus, and leg obstruction count (`0..=2`).
#[must_use]
pub fn score_diffraction_waypoint(
    listener_pos: SpatialPosition3D,
    emitter_pos: SpatialPosition3D,
    waypoint: SpatialPosition3D,
    aperture_area_sqm: f32,
    blocked_legs: u8,
) -> Option<DiffractionPathResult> {
    if !vec3_is_finite(listener_pos) || !vec3_is_finite(emitter_pos) || !vec3_is_finite(waypoint) {
        return None;
    }
    let v_ep = vec3_sub(waypoint, emitter_pos);
    let v_pl = vec3_sub(listener_pos, waypoint);
    let d_ep = libm::sqrtf(vec3_len_sq(v_ep));
    let d_pl = libm::sqrtf(vec3_len_sq(v_pl));
    if !d_ep.is_finite() || !d_pl.is_finite() || d_ep <= 1.0e-4 || d_pl <= 1.0e-4 {
        return None;
    }
    let d_direct = libm::sqrtf(vec3_len_sq(vec3_sub(emitter_pos, listener_pos))).max(1.0e-3);
    let d_diff = d_ep + d_pl;
    let u_in = vec3_scale(v_ep, d_ep.recip());
    let u_out = vec3_scale(v_pl, d_pl.recip());
    let theta_rad = libm::acosf(vec3_dot(u_in, u_out).clamp(-1.0, 1.0));
    let warped_doa = vec3_scale(u_out, -1.0);

    let angle_norm = (theta_rad / PI).clamp(0.0, 1.0);
    let angle_db = -9.0 * libm::powf(angle_norm, 0.85);
    let detour_ratio = (d_diff / d_direct).max(1.0);
    let detour_db = (-6.0 * libm::log10f(detour_ratio)).clamp(-6.0, 0.0);
    let aperture_ramp = (theta_rad / 0.25).clamp(0.0, 1.0);
    let area_scale =
        libm::sqrtf(aperture_area_sqm.max(0.1) / PEDESTRIAN_PORTAL_REF_AREA_SQM).clamp(0.65, 1.45);
    let aperture_bonus = ((area_scale - 0.65) * 2.0).clamp(0.0, 1.6) * aperture_ramp;
    let angle_with_aperture_db = (angle_db + aperture_bonus).min(0.0);
    let blocked_penalty_db = -6.0 * f32::from(blocked_legs);
    let diffraction_db =
        (angle_with_aperture_db + detour_db + blocked_penalty_db).clamp(MAX_WALL_OCCLUSION_DB, 0.0);
    let lowpass_cutoff_hz = compute_diffraction_lowpass_hz(theta_rad, detour_ratio);

    Some(DiffractionPathResult {
        waypoint,
        warped_doa,
        diffracted_path_length_m: d_diff,
        diffraction_angle_rad: theta_rad,
        diffraction_db,
        lowpass_cutoff_hz,
        path_delay_secs: d_diff / SPEED_OF_SOUND_MPS,
        blocked_legs,
    })
}

fn is_better_diffraction(
    candidate: &DiffractionPathResult,
    current: &DiffractionPathResult,
) -> bool {
    if candidate.blocked_legs != current.blocked_legs {
        return candidate.blocked_legs < current.blocked_legs;
    }
    if (candidate.diffraction_db - current.diffraction_db).abs() > 0.05 {
        candidate.diffraction_db > current.diffraction_db
    } else {
        candidate.diffracted_path_length_m < current.diffracted_path_length_m
    }
}

/// Evaluates shortest-path / lowest-loss diffraction across `portals` using a caller-supplied
/// segment occlusion predicate `is_leg_blocked(start, end) -> bool` (`0` heap allocations).
#[must_use]
pub fn evaluate_portal_diffraction<F>(
    listener_pos: SpatialPosition3D,
    emitter_pos: SpatialPosition3D,
    portals: &[AcousticPortal],
    mut is_leg_blocked: F,
) -> Option<DiffractionPathResult>
where
    F: FnMut(SpatialPosition3D, SpatialPosition3D) -> bool,
{
    if !vec3_is_finite(listener_pos) || !vec3_is_finite(emitter_pos) || portals.is_empty() {
        return None;
    }
    let mut best: Option<DiffractionPathResult> = None;
    for portal in portals {
        if !vec3_is_finite(portal.center)
            || !portal.clear_width_m.is_finite()
            || !portal.clear_height_m.is_finite()
            || portal.clear_width_m <= 0.0
            || portal.clear_height_m <= 0.0
        {
            continue;
        }
        let anchor = clamped_portal_anchor(portal, listener_pos, emitter_pos);
        let blocked_legs = u8::from(is_leg_blocked(listener_pos, anchor))
            + u8::from(is_leg_blocked(anchor, emitter_pos));
        let area = portal.clear_width_m * portal.clear_height_m;
        if let Some(res) =
            score_diffraction_waypoint(listener_pos, emitter_pos, anchor, area, blocked_legs)
            && best
                .as_ref()
                .is_none_or(|cur| is_better_diffraction(&res, cur))
        {
            best = Some(res);
        }
    }
    best
}

/// Inverse-distance linear attenuation with smooth cutoff to exact `0.0` at `>= max_radius_m`.
#[must_use]
pub fn compute_distance_attenuation(
    distance_m: f32,
    ref_distance_m: f32,
    max_radius_m: f32,
    rolloff: f32,
) -> f32 {
    if !distance_m.is_finite() || distance_m < 0.0 {
        return 0.0;
    }
    let max_r = sanitize_finite_zero(max_radius_m);
    if max_r <= 0.0 || distance_m >= max_r {
        return 0.0;
    }
    let ref_d = sanitize_clamp(
        ref_distance_m,
        DEFAULT_PROXIMITY_REF_DISTANCE_M,
        MIN_REF_DISTANCE_M,
        max_r,
    );
    let safe_rolloff = sanitize_clamp(rolloff, 1.0, 0.0, 4.0);
    if distance_m <= ref_d {
        return 1.0;
    }
    let raw = ref_d / (ref_d + safe_rolloff * (distance_m - ref_d));
    let taper_start = max_r * 0.85;
    let edge_taper = if distance_m > taper_start {
        let span = (max_r - taper_start).max(1.0e-4);
        ((max_r - distance_m) / span).clamp(0.0, 1.0)
    } else {
        1.0
    };
    (raw * edge_taper).clamp(0.0, 1.0)
}

/// Spatial emitter descriptor submitted to [`ProximityDominanceMixer::evaluate_into`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProximityEmitterInput {
    /// Stable emitter identifier (`0..64` use the `O(1)` bitmask fast slew table).
    pub source_id: u64,
    /// Emitter world-space position (`m`).
    pub position: SpatialPosition3D,
    /// Emitter linear velocity (`m/s`).
    pub velocity: SpatialPosition3D,
    /// Nominal linear emitter gain in `[0.0, 2.0]`.
    pub base_gain: f32,
    /// Reference distance (`m`) within which distance attenuation is `0 dB`.
    pub ref_distance_m: f32,
    /// Maximum audible radius (`m`, emitters at `>= max_radius_m` are culled).
    pub max_radius_m: f32,
    /// Doppler pitch intensity scale (`0.0` = disabled, `1.0` = physical).
    pub doppler_scale: f32,
    /// `true` when this emitter lives outdoors and receives `exterior_duck_db`.
    pub is_exterior: bool,
}

/// Configuration for [`ProximityDominanceMixer`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProximityMixConfig {
    /// Gain offset in decibels for rank `0` primary winner (`0.0 dB`).
    pub primary_db: f32,
    /// Gain offset in decibels for rank `1` secondary emitter (`-6.0 dB`).
    pub secondary_db: f32,
    /// Additional ducking in decibels applied to exterior emitters (`<= 0.0`).
    pub exterior_duck_db: f32,
    /// Frame-rate-independent exponential gain slew time constant (`s`).
    pub slew_tau_secs: f32,
    /// Inverse-distance rolloff factor (`1.0` = physical).
    pub rolloff: f32,
}

impl Default for ProximityMixConfig {
    fn default() -> Self {
        Self {
            primary_db: DEFAULT_PROXIMITY_PRIMARY_DB,
            secondary_db: DEFAULT_PROXIMITY_SECONDARY_DB,
            exterior_duck_db: 0.0,
            slew_tau_secs: DEFAULT_PROXIMITY_SLEW_TAU_SECS,
            rolloff: 1.0,
        }
    }
}

/// Evaluated per-emitter mix parameters emitted by [`ProximityDominanceMixer::evaluate_into`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProximityMixOutput {
    /// Emitter identifier matching [`ProximityEmitterInput::source_id`].
    pub source_id: u64,
    /// Sorted distance rank (`0` = primary winner, `1` = secondary, `>= 2` = muted).
    pub rank: usize,
    /// Euclidean distance from listener to emitter (`m`).
    pub distance_m: f32,
    /// Inverse-distance linear attenuation factor in `[0.0, 1.0]`.
    pub distance_gain: f32,
    /// Unsmoothed target linear gain.
    pub target_linear_gain: f32,
    /// `dt`-invariant slewed linear gain ready for audio bus application.
    pub smoothed_linear_gain: f32,
    /// Combined decibel gain (`NEG_INFINITY` when muted).
    pub gain_db: f32,
    /// Listener-local stereo pan in `[-1.0, 1.0]`.
    pub stereo_pan: f32,
    /// Constant-power left channel pan gain.
    pub left_gain: f32,
    /// Constant-power right channel pan gain.
    pub right_gain: f32,
    /// Clamped radial Doppler pitch multiplier in `[0.55, 1.85]`.
    pub doppler_pitch: f32,
    /// `true` when ranked `>= 2` or culled beyond `max_radius_m`.
    pub muted: bool,
}

#[derive(Debug, Clone, Copy)]
struct AudibleCandidate {
    src: ProximityEmitterInput,
    base_gain: f32,
    dist_m: f32,
    dist_atten: f32,
    delta: SpatialPosition3D,
}

#[derive(Debug, Clone, Copy)]
struct CulledCandidate {
    src: ProximityEmitterInput,
    dist_m: f32,
}

#[derive(Clone, Copy)]
struct EmitOutputsContext {
    listener_right: SpatialPosition3D,
    listener_vel_clean: SpatialPosition3D,
    alpha: f32,
}

/// Zero-steady-state-allocation Single-Winner Proximity Dominance Mixer with `O(1)` bitmask gain
/// slew tracking, inverse-distance rolloff, constant-power stereo panning, and radial Doppler.
#[derive(Debug, Clone)]
pub struct ProximityDominanceMixer {
    config: ProximityMixConfig,
    primary_winner_id: Option<u64>,
    fast_slew_gains: [f32; FAST_SLEW_SLOTS],
    fast_slew_mask: u64,
    overflow_slew_gains: Vec<(u64, f32)>,
    audible_scratch: Vec<AudibleCandidate>,
    culled_scratch: Vec<CulledCandidate>,
    seen_overflow_scratch: Vec<u64>,
}

impl Default for ProximityDominanceMixer {
    fn default() -> Self {
        Self::new(ProximityMixConfig::default())
    }
}

impl ProximityDominanceMixer {
    /// Creates a new [`ProximityDominanceMixer`] pre-allocated for up to `64` sources and `16`
    /// overflow (`source_id >= 64`) slew slots.
    #[must_use]
    pub fn new(config: ProximityMixConfig) -> Self {
        Self::with_capacity(config, FAST_SLEW_SLOTS, 16)
    }

    /// Creates a [`ProximityDominanceMixer`] pre-allocated for `max_sources` emitters and
    /// `max_overflow_ids` concurrent sparse (`>= 64`) emitter IDs for zero RT allocations.
    #[must_use]
    pub fn with_capacity(
        config: ProximityMixConfig,
        max_sources: usize,
        max_overflow_ids: usize,
    ) -> Self {
        let cap_sources = max_sources.max(FAST_SLEW_SLOTS);
        let cap_overflow = max_overflow_ids.max(16);
        Self {
            config,
            primary_winner_id: None,
            fast_slew_gains: [0.0; FAST_SLEW_SLOTS],
            fast_slew_mask: 0,
            overflow_slew_gains: Vec::with_capacity(cap_overflow),
            audible_scratch: Vec::with_capacity(cap_sources),
            culled_scratch: Vec::with_capacity(cap_sources),
            seen_overflow_scratch: Vec::with_capacity(cap_overflow),
        }
    }

    /// Updates mixer configuration in place (`0` allocations).
    pub const fn set_config(&mut self, config: ProximityMixConfig) {
        self.config = config;
    }

    /// Returns the active [`ProximityMixConfig`].
    #[inline]
    #[must_use]
    pub const fn config(&self) -> ProximityMixConfig {
        self.config
    }

    /// Returns the most recently ranked primary winner emitter ID, if any.
    #[inline]
    #[must_use]
    pub const fn primary_winner_id(&self) -> Option<u64> {
        self.primary_winner_id
    }

    /// Clears all slewed gain memory and resets primary winner state (`0` allocations).
    pub fn reset(&mut self) {
        self.primary_winner_id = None;
        self.fast_slew_gains.fill(0.0);
        self.fast_slew_mask = 0;
        self.overflow_slew_gains.clear();
    }

    /// Evaluates proximity dominance, stereo pan, Doppler pitch, and `dt`-invariant slewed gains
    /// across `sources`, writing directly into caller-owned `out` with zero steady-state heap
    /// allocations when `sources.len() <= max_sources` (default `64`, configurable via
    /// [`Self::with_capacity`]), `sources.len() <= out.capacity()`, and concurrent sparse IDs
    /// (`>= 64`) fit within `max_overflow_ids` (default `16`).
    pub fn evaluate_into(
        &mut self,
        listener_pos: SpatialPosition3D,
        listener_vel: SpatialPosition3D,
        listener_yaw_rad: f32,
        dt_secs: f32,
        sources: &[ProximityEmitterInput],
        out: &mut Vec<ProximityMixOutput>,
    ) {
        let listener_valid = vec3_is_finite(listener_pos);
        let rolloff = self.config.rolloff;
        self.audible_scratch.clear();
        self.culled_scratch.clear();

        for &src in sources {
            let base_gain = sanitize_clamp(src.base_gain, 1.0, 0.0, 2.0);
            if !listener_valid || !vec3_is_finite(src.position) || base_gain <= 0.0 {
                self.culled_scratch.push(CulledCandidate {
                    src,
                    dist_m: f32::INFINITY,
                });
                continue;
            }
            let delta = vec3_sub(src.position, listener_pos);
            let dist_sq = vec3_len_sq(delta);
            let max_r = src.max_radius_m;
            if dist_sq.is_finite() && max_r.is_finite() && max_r > 0.0 && dist_sq < max_r * max_r {
                let dist_m = libm::sqrtf(dist_sq);
                let dist_atten =
                    compute_distance_attenuation(dist_m, src.ref_distance_m, max_r, rolloff);
                if dist_atten > 0.0 {
                    self.audible_scratch.push(AudibleCandidate {
                        src,
                        base_gain,
                        dist_m,
                        dist_atten,
                        delta,
                    });
                    continue;
                }
                self.culled_scratch.push(CulledCandidate { src, dist_m });
                continue;
            }
            let dist_m = if dist_sq.is_finite() {
                libm::sqrtf(dist_sq)
            } else {
                f32::INFINITY
            };
            self.culled_scratch.push(CulledCandidate { src, dist_m });
        }

        self.audible_scratch.sort_unstable_by(|a, b| {
            a.dist_m
                .total_cmp(&b.dist_m)
                .then_with(|| a.src.source_id.cmp(&b.src.source_id))
        });
        self.primary_winner_id = self.audible_scratch.first().map(|a| a.src.source_id);

        let tau = sanitize_clamp(
            self.config.slew_tau_secs,
            DEFAULT_PROXIMITY_SLEW_TAU_SECS,
            1.0e-3,
            4.0,
        );
        let dt = sanitize_clamp(dt_secs, 0.0, 0.0, 1.0);
        let alpha = if dt > 0.0 {
            1.0 - safe_exp_neg(dt / tau)
        } else {
            0.0
        };
        let (sin_y, cos_y) = sincos_exact_f32(sanitize_finite_zero(listener_yaw_rad));
        let listener_right = SpatialPosition3D::new(cos_y, 0.0, -sin_y);
        let listener_vel_clean = SpatialPosition3D::new(
            sanitize_finite_zero(listener_vel.x),
            sanitize_finite_zero(listener_vel.y),
            sanitize_finite_zero(listener_vel.z),
        );

        let audible = core::mem::take(&mut self.audible_scratch);
        let culled = core::mem::take(&mut self.culled_scratch);
        let mut seen_overflow = core::mem::take(&mut self.seen_overflow_scratch);
        let ctx = EmitOutputsContext {
            listener_right,
            listener_vel_clean,
            alpha,
        };
        let seen_fast_mask = self.emit_outputs(&audible, &culled, ctx, &mut seen_overflow, out);
        self.decay_stale_slew_entries(seen_fast_mask, &mut seen_overflow, alpha);
        self.audible_scratch = audible;
        self.culled_scratch = culled;
        self.seen_overflow_scratch = seen_overflow;
    }

    fn emit_outputs(
        &mut self,
        audible: &[AudibleCandidate],
        culled: &[CulledCandidate],
        ctx: EmitOutputsContext,
        seen_overflow: &mut Vec<u64>,
        out: &mut Vec<ProximityMixOutput>,
    ) -> u64 {
        out.clear();
        let needed = audible.len() + culled.len();
        if out.capacity() < needed {
            out.reserve(needed - out.len());
        }
        seen_overflow.clear();
        let mut seen_fast_mask = 0_u64;

        for (rank, item) in audible.iter().enumerate() {
            if item.src.source_id < FAST_SLEW_SLOTS as u64 {
                seen_fast_mask |= 1_u64 << item.src.source_id;
            } else {
                seen_overflow.push(item.src.source_id);
            }
            let (pan, left_gain, right_gain, doppler_pitch) = if item.dist_m > 1.0e-4 {
                let inv_dist = item.dist_m.recip();
                let unit = vec3_scale(item.delta, inv_dist);
                let raw_pan = (unit.x * ctx.listener_right.x + unit.z * ctx.listener_right.z)
                    .clamp(-1.0, 1.0);
                let near_width = (item.dist_m * (1.0 / WARPED_PAN_NEAR_FIELD_M)).clamp(0.0, 1.0);
                let p = (raw_pan * near_width).clamp(-1.0, 1.0);
                let (lg, rg) = constant_power_pan(p);
                let dp = compute_doppler_ratio(
                    unit,
                    ctx.listener_vel_clean,
                    item.src.velocity,
                    item.src.doppler_scale,
                );
                (p, lg, rg, dp)
            } else {
                (0.0, FRAC_1_SQRT_2, FRAC_1_SQRT_2, 1.0)
            };

            let (gain_db, target_linear, muted) = if rank >= 2 {
                (f32::NEG_INFINITY, 0.0, true)
            } else {
                let tier_db = if rank == 0 {
                    sanitize_clamp(
                        self.config.primary_db,
                        DEFAULT_PROXIMITY_PRIMARY_DB,
                        MUTE_FLOOR_DB,
                        MAX_SAFE_GAIN_DB,
                    )
                } else {
                    sanitize_clamp(
                        self.config.secondary_db,
                        DEFAULT_PROXIMITY_SECONDARY_DB,
                        MUTE_FLOOR_DB,
                        MAX_SAFE_GAIN_DB,
                    )
                };
                let ext_db = if item.src.is_exterior {
                    sanitize_clamp(self.config.exterior_duck_db, 0.0, MUTE_FLOOR_DB, 0.0)
                } else {
                    0.0
                };
                let base_db = linear_to_db_clamped(item.base_gain);
                let total_db = tier_db + ext_db + linear_to_db_clamped(item.dist_atten) + base_db;
                let lin = db_to_linear_clamped(total_db).max(0.0);
                (total_db, lin, false)
            };

            let smoothed = self.step_slew_gain(item.src.source_id, target_linear, ctx.alpha);
            out.push(ProximityMixOutput {
                source_id: item.src.source_id,
                rank,
                distance_m: item.dist_m,
                distance_gain: item.dist_atten,
                target_linear_gain: target_linear,
                smoothed_linear_gain: smoothed,
                gain_db,
                stereo_pan: pan,
                left_gain,
                right_gain,
                doppler_pitch,
                muted,
            });
        }

        let base_rank = audible.len();
        for (offset, item) in culled.iter().enumerate() {
            if item.src.source_id < FAST_SLEW_SLOTS as u64 {
                seen_fast_mask |= 1_u64 << item.src.source_id;
            } else {
                seen_overflow.push(item.src.source_id);
            }
            let smoothed = self.step_slew_gain(item.src.source_id, 0.0, ctx.alpha);
            out.push(ProximityMixOutput {
                source_id: item.src.source_id,
                rank: base_rank + offset,
                distance_m: item.dist_m,
                distance_gain: 0.0,
                target_linear_gain: 0.0,
                smoothed_linear_gain: smoothed,
                gain_db: f32::NEG_INFINITY,
                stereo_pan: 0.0,
                left_gain: FRAC_1_SQRT_2,
                right_gain: FRAC_1_SQRT_2,
                doppler_pitch: 1.0,
                muted: true,
            });
        }
        seen_fast_mask
    }

    #[inline]
    fn step_slew_gain(&mut self, source_id: u64, target: f32, alpha: f32) -> f32 {
        let clean_target = sanitize_finite_zero(target).max(0.0);
        if source_id < FAST_SLEW_SLOTS as u64 {
            let slot = source_id as usize;
            let bit = 1_u64 << slot;
            if let Some(cur) = self.fast_slew_gains.get_mut(slot) {
                let prev = if (self.fast_slew_mask & bit) != 0 {
                    *cur
                } else {
                    0.0
                };
                let next = prev + (clean_target - prev) * alpha;
                if next > SLEW_PRUNE_EPSILON || clean_target > SLEW_PRUNE_EPSILON {
                    *cur = next;
                    self.fast_slew_mask |= bit;
                    return next;
                }
                *cur = 0.0;
                self.fast_slew_mask &= !bit;
            }
            return 0.0;
        }
        match self
            .overflow_slew_gains
            .binary_search_by_key(&source_id, |&(id, _)| id)
        {
            Ok(idx) => {
                if let Some((_, val)) = self.overflow_slew_gains.get_mut(idx) {
                    let next = *val + (clean_target - *val) * alpha;
                    if next > SLEW_PRUNE_EPSILON || clean_target > SLEW_PRUNE_EPSILON {
                        *val = next;
                        return next;
                    }
                    self.overflow_slew_gains.remove(idx);
                }
            }
            Err(insert_idx) => {
                let next = clean_target * alpha;
                if next > SLEW_PRUNE_EPSILON || clean_target > SLEW_PRUNE_EPSILON {
                    self.overflow_slew_gains
                        .insert(insert_idx, (source_id, next));
                    return next;
                }
            }
        }
        0.0
    }

    #[inline]
    fn decay_stale_slew_entries(
        &mut self,
        seen_fast_mask: u64,
        seen_overflow: &mut [u64],
        alpha: f32,
    ) {
        let decay = (1.0 - alpha).clamp(0.0, 1.0);
        let mut stale_mask = self.fast_slew_mask & !seen_fast_mask;
        while stale_mask != 0 {
            let slot = stale_mask.trailing_zeros() as usize;
            stale_mask &= stale_mask - 1;
            if let Some(gain_slot) = self.fast_slew_gains.get_mut(slot) {
                let next = sanitize_finite_zero(*gain_slot).max(0.0) * decay;
                if next > SLEW_PRUNE_EPSILON {
                    *gain_slot = next;
                } else {
                    *gain_slot = 0.0;
                    self.fast_slew_mask &= !(1_u64 << slot);
                }
            }
        }
        if !self.overflow_slew_gains.is_empty() {
            seen_overflow.sort_unstable();
            self.overflow_slew_gains.retain_mut(|(id, val)| {
                match seen_overflow.binary_search(id) {
                    Ok(_idx) => true,
                    Err(_pos) => {
                        let next = sanitize_finite_zero(*val).max(0.0) * decay;
                        *val = next;
                        next > SLEW_PRUNE_EPSILON
                    }
                }
            });
        }
    }
}

#[inline]
#[must_use]
fn compute_doppler_ratio(
    unit_listener_to_emitter: SpatialPosition3D,
    listener_vel: SpatialPosition3D,
    emitter_vel: SpatialPosition3D,
    doppler_scale: f32,
) -> f32 {
    let scale = sanitize_clamp(doppler_scale, 1.0, 0.0, 2.0);
    if scale <= 0.0 {
        return 1.0;
    }
    let e_vel = SpatialPosition3D::new(
        sanitize_finite_zero(emitter_vel.x),
        sanitize_finite_zero(emitter_vel.y),
        sanitize_finite_zero(emitter_vel.z),
    );
    let v_listener_toward = vec3_dot(listener_vel, unit_listener_to_emitter)
        .clamp(-DOPPLER_MAX_RADIAL_SPEED_MPS, DOPPLER_MAX_RADIAL_SPEED_MPS);
    let v_emitter_toward = (-vec3_dot(e_vel, unit_listener_to_emitter))
        .clamp(-DOPPLER_MAX_RADIAL_SPEED_MPS, DOPPLER_MAX_RADIAL_SPEED_MPS);
    let raw_ratio =
        (SPEED_OF_SOUND_MPS + v_listener_toward) / (SPEED_OF_SOUND_MPS - v_emitter_toward);
    (1.0 + (raw_ratio - 1.0) * scale).clamp(DOPPLER_PITCH_MIN, DOPPLER_PITCH_MAX)
}
