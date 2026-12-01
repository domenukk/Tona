use alloc::{format, string::String, vec::Vec};

use tona_studio_protocol::{
    ids::{Beat, TrackId},
    intent::StudioIntent,
};

use crate::{
    intents::{DomainKind, Reject, StateDelta},
    state::{AutomationLaneState, AutomationPointState, StudioState, TrackState},
};

/// Supported automation curve types (`#smooth`, `#lin`, `#exp`, `#step`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutomationCurveType {
    /// Half-cosine ease in and out (`#smooth`).
    Smooth,
    /// Linear interpolation (`#lin`).
    Lin,
    /// Cubic exponential ease (`#exp`).
    Exp,
    /// Step / hold until endpoint (`#step`).
    Step,
}

impl AutomationCurveType {
    /// Parses a curve tag string into an [`AutomationCurveType`].
    ///
    /// # Errors
    /// Returns [`Reject`] if the curve type identifier is not recognized.
    pub fn parse(s: &str) -> Result<Self, Reject> {
        let trimmed = s.trim();
        let stripped = if let Some(stripped_val) = trimmed.strip_prefix('#') {
            stripped_val
        } else {
            trimmed
        };

        if stripped.eq_ignore_ascii_case("smooth")
            || stripped.eq_ignore_ascii_case("scurve")
            || stripped.eq_ignore_ascii_case("s-curve")
            || stripped.eq_ignore_ascii_case("s_curve")
        {
            Ok(Self::Smooth)
        } else if stripped.eq_ignore_ascii_case("lin") || stripped.eq_ignore_ascii_case("linear") {
            Ok(Self::Lin)
        } else if stripped.eq_ignore_ascii_case("exp")
            || stripped.eq_ignore_ascii_case("exponential")
        {
            Ok(Self::Exp)
        } else if stripped.eq_ignore_ascii_case("step")
            || stripped.eq_ignore_ascii_case("hold")
            || stripped.eq_ignore_ascii_case("instant")
        {
            Ok(Self::Step)
        } else {
            Err(Reject::bad_request(format!(
                "Invalid automation curve type '{s}'. Expected #smooth, #lin, #exp, or #step"
            )))
        }
    }

    /// Canonical curve identifier name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Smooth => "smooth",
            Self::Lin => "lin",
            Self::Exp => "exp",
            Self::Step => "step",
        }
    }

    /// Canonical `Tona` tag name.
    #[must_use]
    pub const fn tag_str(self) -> &'static str {
        match self {
            Self::Smooth => "#smooth",
            Self::Lin => "#lin",
            Self::Exp => "#exp",
            Self::Step => "#step",
        }
    }
}

/// Parameter physical unit for automation interpolation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParameterUnit {
    /// Log-Hz perceptual frequency scaling.
    Hz,
    /// Decibels linear volume scaling.
    Decibels,
    /// Percentage unit (0..100).
    Percent,
    /// General linear scalar.
    Linear,
}

fn cos_pi_unit(clamped_t: f64) -> f64 {
    if clamped_t <= 0.0 {
        return 1.0;
    }
    if clamped_t >= 1.0 {
        return -1.0;
    }
    let (u, sign) = if clamped_t <= 0.5 {
        (clamped_t, 1.0)
    } else {
        (1.0 - clamped_t, -1.0)
    };
    let x = core::f64::consts::PI * u;
    let x2 = x * x;
    let mut sum = 1.0_f64;
    let mut term = 1.0_f64;
    for k in 1..=9_u32 {
        let denom = f64::from((2 * k - 1) * (2 * k));
        term *= -x2 / denom;
        sum += term;
    }
    sign * sum
}

fn powf_positive(ratio: f64, u: f64) -> f64 {
    if u <= 0.0 || (ratio - 1.0).abs() <= f64::EPSILON {
        return 1.0;
    }
    if (u - 1.0).abs() <= f64::EPSILON {
        return ratio;
    }
    let (norm_val, sub_adj) = if ratio < f64::MIN_POSITIVE {
        (ratio * 4_503_599_627_370_496.0, -52_i64)
    } else {
        (ratio, 0_i64)
    };
    let bits = norm_val.to_bits();
    let raw_exp = ((bits >> 52) & 0x7ff) as i64 - 1023 + sub_adj;
    let mant = f64::from_bits((bits & 0x000f_ffff_ffff_ffff) | 0x3ff0_0000_0000_0000);
    let (m, exp2) = if mant > core::f64::consts::SQRT_2 {
        (mant * 0.5, raw_exp + 1)
    } else {
        (mant, raw_exp)
    };
    let z = (m - 1.0) / (m + 1.0);
    let z2 = z * z;
    let mut ln_sum = 0.0_f64;
    let mut z_term = z;
    for k in 0..10_u32 {
        ln_sum += z_term / f64::from(2 * k + 1);
        z_term *= z2;
    }
    let y = u * ((exp2 as f64) * core::f64::consts::LN_2 + 2.0 * ln_sum);
    let k_f = y / core::f64::consts::LN_2;
    let k = if k_f >= 0.0 {
        (k_f + 0.5) as i64
    } else {
        (k_f - 0.5) as i64
    };
    let r = y - (k as f64) * core::f64::consts::LN_2;
    let mut exp_r = 1.0_f64;
    let mut r_term = 1.0_f64;
    for i in 1..=16_u32 {
        r_term *= r / f64::from(i);
        exp_r += r_term;
    }
    let clamped_k = k.clamp(-1022, 1023);
    let pow2_k = f64::from_bits(((clamped_k + 1023) as u64) << 52);
    exp_r * pow2_k
}

/// Evaluates normalized curve progress in `[0.0, 1.0]` with tension warping.
#[must_use]
pub fn evaluate_curve_easing(t: f64, curve: AutomationCurveType, tension: f32) -> f64 {
    let clamped_t = t.clamp(0.0, 1.0);
    let base_u = match curve {
        AutomationCurveType::Smooth => 0.5 * (1.0 - cos_pi_unit(clamped_t)),
        AutomationCurveType::Lin => clamped_t,
        AutomationCurveType::Exp => clamped_t * clamped_t * clamped_t,
        AutomationCurveType::Step => {
            if clamped_t >= 1.0 {
                1.0
            } else {
                0.0
            }
        }
    };

    if curve == AutomationCurveType::Step || tension.abs() < 1e-6 {
        return base_u;
    }

    let clamped_tension = (tension as f64).clamp(-1.0, 1.0);
    let tension_warp = base_u + clamped_tension * base_u * (1.0 - base_u);
    tension_warp.clamp(0.0, 1.0)
}

/// Computes the interpolated value of an automation lane at a given beat.
#[must_use]
pub fn compute_lane_value(
    lane: &AutomationLaneState,
    beat: Beat,
    unit: ParameterUnit,
) -> Option<f32> {
    if lane.points.is_empty() {
        return None;
    }
    if lane.points.len() == 1 {
        return Some(lane.points[0].value);
    }

    let first = &lane.points[0];
    if beat.0 <= first.position.0 {
        return Some(first.value);
    }
    let last = lane.points.last()?;
    if beat.0 >= last.position.0 {
        return Some(last.value);
    }

    let mut seg_idx = 0usize;
    for i in 0..lane.points.len() - 1 {
        if lane.points[i].position.0 <= beat.0 && beat.0 <= lane.points[i + 1].position.0 {
            seg_idx = i;
            break;
        }
    }

    let p0 = &lane.points[seg_idx];
    let p1 = &lane.points[seg_idx + 1];
    let span = p1.position.0 - p0.position.0;
    if span.abs() < 1e-9 {
        return Some(p0.value);
    }

    let t = (beat.0 - p0.position.0) / span;
    let curve = AutomationCurveType::parse(&p0.curve_type).unwrap_or(AutomationCurveType::Smooth);
    let u = evaluate_curve_easing(t, curve, p0.tension);

    let v0 = p0.value as f64;
    let v1 = p1.value as f64;
    if unit == ParameterUnit::Hz && p0.value > 0.0 && p1.value > 0.0 {
        let hz = v0 * powf_positive(v1 / v0, u);
        Some(hz as f32)
    } else {
        let lin = v0 + (v1 - v0) * u;
        Some(lin as f32)
    }
}

/// Computes the log-Hz interpolated frequency of an automation lane at a given beat.
#[must_use]
pub fn compute_lane_value_log_hz(lane: &AutomationLaneState, beat: Beat) -> Option<f32> {
    compute_lane_value(lane, beat, ParameterUnit::Hz)
}

/// Handles automation lane intents against [`StudioState`].
///
/// # Errors
/// Returns [`Reject`] if track ID, lane ID, or point index is not found, or bounds are invalid.
pub fn handle_automation_intent(
    state: &mut StudioState,
    intent: StudioIntent,
) -> Result<StateDelta, Reject> {
    match intent {
        StudioIntent::UpsertAutomationPoint {
            track_id,
            lane_id,
            position,
            value,
        } => upsert_automation_point(state, track_id, lane_id, position, value),
        StudioIntent::MoveAutomationPoint {
            track_id,
            lane_id,
            point_index,
            new_position,
            new_value,
        } => move_automation_point(
            state,
            track_id,
            lane_id,
            point_index,
            new_position,
            new_value,
        ),
        StudioIntent::DeleteAutomationPoint {
            track_id,
            lane_id,
            point_index,
        } => delete_automation_point(state, track_id, lane_id, point_index),
        StudioIntent::SetAutomationCurve {
            track_id,
            lane_id,
            segment_index,
            curve_type,
            tension,
        } => set_automation_curve(state, track_id, lane_id, segment_index, curve_type, tension),
        _ => Err(Reject::bad_request("Unsupported automation intent")),
    }
}

fn find_track_mut(state: &mut StudioState, track_id: TrackId) -> Result<&mut TrackState, Reject> {
    state
        .find_track_mut(track_id)
        .ok_or_else(|| Reject::not_found(format!("Track {track_id} not found")))
}

fn get_or_insert_automation_lane(
    track: &mut TrackState,
    lane_id: u32,
) -> Result<&mut AutomationLaneState, Reject> {
    if !track.automation_lanes.iter().any(|l| l.lane_id == lane_id) {
        track.automation_lanes.push(AutomationLaneState {
            lane_id,
            points: Vec::new(),
        });
    }
    track
        .automation_lanes
        .iter_mut()
        .find(|l| l.lane_id == lane_id)
        .ok_or_else(|| Reject::bad_request("Failed to find or create automation lane"))
}

fn find_track_and_lane_mut(
    state: &mut StudioState,
    track_id: TrackId,
    lane_id: u32,
) -> Result<&mut AutomationLaneState, Reject> {
    let track = find_track_mut(state, track_id)?;
    track
        .automation_lanes
        .iter_mut()
        .find(|l| l.lane_id == lane_id)
        .ok_or_else(|| {
            Reject::not_found(format!(
                "Automation lane {lane_id} not found on track {track_id}"
            ))
        })
}

/// Minimum audible filter cutoff in Hz (`SPEC.md` §2.1).
pub const CUTOFF_MIN_HZ: f64 = 20.0;
/// Maximum audible filter cutoff in Hz (`SPEC.md` §2.1).
pub const CUTOFF_MAX_HZ: f64 = 20_000.0;

const NORMALIZED_UNIT_MAX: f64 = 1.0;
const LANE_ID_CUTOFF: u32 = 0;
const LANE_ID_RESONANCE: u32 = 1;
const LANE_ID_GAIN: u32 = 2;
const LANE_ID_PAN: u32 = 3;
const LANE_ID_DRIVE: u32 = 4;
const LANE_ID_MIX: u32 = 5;
const LANE_ID_BPM: u32 = 6;
const PARAM_GAIN: &str = "gain";
const PARAM_CUTOFF: &str = "cutoff";
const PARAM_RESONANCE: &str = "res";
const PARAM_PAN: &str = "pan";
const PARAM_DRIVE: &str = "drive";
const PARAM_MIX: &str = "mix";
const PARAM_BPM: &str = "bpm";
const UNIT_SUFFIX_HZ: &str = "hz";

/// Canonical automation lane parameter domain mapped by `lane_id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutomationLaneParameter {
    /// Track gain scalar (`0.0..=1.0`).
    Gain,
    /// Filter cutoff frequency (`20.0..=20_000.0 Hz`, logarithmic when normalized `0.0..=1.0`).
    Cutoff,
    /// Filter resonance (`0.0..=1.0`).
    Resonance,
    /// Stereo pan (`-1.0..=1.0`).
    Pan,
    /// Saturation/filter drive (`0.0..=1.0`).
    Drive,
    /// Effect wet/dry mix (`0.0..=1.0`).
    Mix,
    /// Song master tempo (`bpm`).
    Bpm,
}

impl AutomationLaneParameter {
    /// Canonical `0`-based numeric `lane_id` (`0=Cutoff..6=Bpm`) for this parameter.
    #[must_use]
    pub const fn lane_id(self) -> u32 {
        match self {
            Self::Cutoff => LANE_ID_CUTOFF,
            Self::Resonance => LANE_ID_RESONANCE,
            Self::Gain => LANE_ID_GAIN,
            Self::Pan => LANE_ID_PAN,
            Self::Drive => LANE_ID_DRIVE,
            Self::Mix => LANE_ID_MIX,
            Self::Bpm => LANE_ID_BPM,
        }
    }

    /// Maps a `0`-based numeric `lane_id` (`0=Cutoff..6=Bpm`) to its canonical
    /// [`AutomationLaneParameter`].
    #[must_use]
    pub const fn from_lane_id(lane_id: u32) -> Self {
        match lane_id {
            LANE_ID_CUTOFF => Self::Cutoff,
            LANE_ID_RESONANCE => Self::Resonance,
            LANE_ID_PAN => Self::Pan,
            LANE_ID_DRIVE => Self::Drive,
            LANE_ID_MIX => Self::Mix,
            LANE_ID_BPM => Self::Bpm,
            _ => Self::Gain,
        }
    }

    /// Canonical `Tona` parameter identifier.
    #[must_use]
    pub const fn as_param_str(self) -> &'static str {
        match self {
            Self::Gain => PARAM_GAIN,
            Self::Cutoff => PARAM_CUTOFF,
            Self::Resonance => PARAM_RESONANCE,
            Self::Pan => PARAM_PAN,
            Self::Drive => PARAM_DRIVE,
            Self::Mix => PARAM_MIX,
            Self::Bpm => PARAM_BPM,
        }
    }

    /// Canonical `Tona` unit suffix when required by strict parameter validation.
    #[must_use]
    pub const fn unit_suffix(self) -> Option<&'static str> {
        match self {
            Self::Cutoff => Some(UNIT_SUFFIX_HZ),
            Self::Gain | Self::Resonance | Self::Pan | Self::Drive | Self::Mix | Self::Bpm => None,
        }
    }

    /// Resolves `raw_value` into the parameter's physical domain (scaling normalized `0.0..=1.0`
    /// cutoff inputs logarithmically into `20.0..=20_000.0 Hz` and clamping Hz inputs).
    #[must_use]
    pub fn resolve_domain_value(self, raw_value: f64) -> f64 {
        match self {
            Self::Cutoff => {
                if !raw_value.is_finite() {
                    return CUTOFF_MIN_HZ;
                }
                if raw_value >= CUTOFF_MIN_HZ {
                    raw_value.clamp(CUTOFF_MIN_HZ, CUTOFF_MAX_HZ)
                } else {
                    let norm = raw_value.clamp(0.0, NORMALIZED_UNIT_MAX);
                    CUTOFF_MIN_HZ * powf_positive(CUTOFF_MAX_HZ / CUTOFF_MIN_HZ, norm)
                }
            }
            Self::Gain | Self::Resonance | Self::Pan | Self::Drive | Self::Mix | Self::Bpm => {
                raw_value
            }
        }
    }

    /// Formats `raw_value` into a canonical `Tona` literal and its resolved numeric domain value.
    #[must_use]
    pub fn format_code_literal(self, raw_value: f64) -> (String, f64) {
        let domain = self.resolve_domain_value(raw_value);
        let base = format!("{domain:.2}");
        if let Some(suffix) = self.unit_suffix() {
            let clean = base.strip_suffix(".00").unwrap_or(&base);
            (format!("{clean}{suffix}"), domain)
        } else {
            (base, domain)
        }
    }
}

fn sort_lane_points(points: &mut [AutomationPointState]) {
    points.sort_by(|a, b| {
        a.position
            .0
            .partial_cmp(&b.position.0)
            .unwrap_or(core::cmp::Ordering::Equal)
    });
}

#[cfg(feature = "tonalang")]
fn resolve_lane_target_path(track_name: &str, lane_id: u32) -> String {
    let lane_param = AutomationLaneParameter::from_lane_id(lane_id);
    if lane_param == AutomationLaneParameter::Bpm {
        String::from(PARAM_BPM)
    } else {
        format!("{track_name}.{}", lane_param.as_param_str())
    }
}

#[cfg(feature = "tonalang")]
fn sync_automation_point_to_code(
    state: &mut StudioState,
    track_name: &str,
    lane_id: u32,
    point_index: Option<usize>,
    position_beats: f64,
    value: f64,
    curve_type: &str,
) {
    if state.code_text.is_empty() {
        return;
    }
    let lane_param = AutomationLaneParameter::from_lane_id(lane_id);
    let target = resolve_lane_target_path(track_name, lane_id);
    let domain_value = lane_param.resolve_domain_value(value);
    state.code_text = tonalang::lens::track_stems::upsert_song_automation_point_by_target(
        &state.code_text,
        &target,
        point_index,
        position_beats,
        domain_value,
        Some(curve_type),
    );
}

fn upsert_automation_point(
    state: &mut StudioState,
    track_id: TrackId,
    lane_id: u32,
    position: Beat,
    value: f32,
) -> Result<StateDelta, Reject> {
    let lane_param = AutomationLaneParameter::from_lane_id(lane_id);
    let resolved_value = lane_param.resolve_domain_value(f64::from(value)) as f32;
    let track = find_track_mut(state, track_id)?;
    #[cfg(feature = "tonalang")]
    let track_name = track.name.clone();
    let lane = get_or_insert_automation_lane(track, lane_id)?;

    if let Some(existing) = lane
        .points
        .iter_mut()
        .find(|p| (p.position.0 - position.0).abs() < 1e-6)
    {
        existing.value = resolved_value;
    } else {
        lane.points.push(AutomationPointState {
            position,
            value: resolved_value,
            curve_type: String::from("smooth"),
            tension: 0.0,
        });
        sort_lane_points(&mut lane.points);
    }

    #[cfg(feature = "tonalang")]
    sync_automation_point_to_code(
        state,
        &track_name,
        lane_id,
        None,
        position.0,
        f64::from(resolved_value),
        "#smooth",
    );

    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Upserted automation point at {position} value {resolved_value} on lane {lane_id}"),
        DomainKind::Devices,
    ))
}

fn move_automation_point(
    state: &mut StudioState,
    track_id: TrackId,
    lane_id: u32,
    point_index: u32,
    new_position: Beat,
    new_value: f32,
) -> Result<StateDelta, Reject> {
    let lane_param = AutomationLaneParameter::from_lane_id(lane_id);
    let resolved_value = lane_param.resolve_domain_value(f64::from(new_value)) as f32;
    #[cfg(feature = "tonalang")]
    let track_name = state
        .find_track(track_id)
        .map_or_else(String::new, |t| t.name.clone());
    let lane = find_track_and_lane_mut(state, track_id, lane_id)?;
    let idx = point_index as usize;
    if idx >= lane.points.len() {
        return Err(Reject::bad_request(format!(
            "Point index {point_index} out of bounds"
        )));
    }

    #[cfg(feature = "tonalang")]
    let curve_type = lane.points[idx].curve_type.clone();
    lane.points[idx].position = new_position;
    lane.points[idx].value = resolved_value;
    sort_lane_points(&mut lane.points);

    #[cfg(feature = "tonalang")]
    if !track_name.is_empty() {
        sync_automation_point_to_code(
            state,
            &track_name,
            lane_id,
            Some(idx),
            new_position.0,
            f64::from(resolved_value),
            &curve_type,
        );
    }

    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Moved automation point {point_index} to {new_position} value {resolved_value}"),
        DomainKind::Devices,
    ))
}

fn delete_automation_point(
    state: &mut StudioState,
    track_id: TrackId,
    lane_id: u32,
    point_index: u32,
) -> Result<StateDelta, Reject> {
    #[cfg(feature = "tonalang")]
    let track_name = state
        .find_track(track_id)
        .map_or_else(String::new, |t| t.name.clone());
    let lane = find_track_and_lane_mut(state, track_id, lane_id)?;
    let idx = point_index as usize;
    if idx >= lane.points.len() {
        return Err(Reject::bad_request(format!(
            "Point index {point_index} out of bounds"
        )));
    }

    lane.points.remove(idx);
    #[cfg(feature = "tonalang")]
    if !state.code_text.is_empty() {
        let target = resolve_lane_target_path(&track_name, lane_id);
        state.code_text = tonalang::lens::track_stems::delete_song_automation_point_by_target(
            &state.code_text,
            &target,
            idx,
        );
    }

    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!("Deleted automation point {point_index} on lane {lane_id}"),
        DomainKind::Devices,
    ))
}

fn set_automation_curve(
    state: &mut StudioState,
    track_id: TrackId,
    lane_id: u32,
    segment_index: u32,
    curve_type: String,
    tension: f32,
) -> Result<StateDelta, Reject> {
    let parsed_curve = AutomationCurveType::parse(&curve_type)?;
    let clamped_tension = tension.clamp(-1.0, 1.0);
    #[cfg(feature = "tonalang")]
    let track_name = state
        .find_track(track_id)
        .map_or_else(String::new, |t| t.name.clone());

    let lane = find_track_and_lane_mut(state, track_id, lane_id)?;
    let idx = segment_index as usize;
    if idx >= lane.points.len() {
        return Err(Reject::bad_request(format!(
            "Segment index {segment_index} out of bounds"
        )));
    }

    let stored_curve = if curve_type.trim().eq_ignore_ascii_case("s_curve") {
        String::from("s_curve")
    } else {
        String::from(parsed_curve.as_str())
    };
    lane.points[idx].curve_type.clone_from(&stored_curve);
    lane.points[idx].tension = clamped_tension;
    #[cfg(feature = "tonalang")]
    if !track_name.is_empty() && !state.code_text.is_empty() {
        let target = resolve_lane_target_path(&track_name, lane_id);
        state.code_text = tonalang::lens::track_stems::set_song_automation_curve_by_target(
            &state.code_text,
            &target,
            idx,
            parsed_curve.tag_str(),
        );
    }

    let op_id = state.next_op_id();
    state.bump_revision();
    Ok(StateDelta::new(
        op_id,
        format!(
            "Set automation curve {segment_index} to '{stored_curve}' tension {clamped_tension}"
        ),
        DomainKind::Devices,
    ))
}
