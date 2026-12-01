//! Deterministic Gaussian micro-timing jitter and velocity spread humanization.

use alloc::{string::ToString, vec::Vec};

use fast_rands::{Rand, StdRand};
use hashbrown::HashMap;

use crate::{
    evaluator::{
        constants::{
            DEFAULT_VELOCITY, EVENT_CHORDS, EVENT_NOTE_GLIDE, EVENT_NOTE_ON, EVENT_PLAY_CHORD,
            EVENT_STEP, EVENT_TRIGGER, PARAM_NOMINAL_TIME, PARAM_NOMINAL_VEL, PARAM_VEL,
            PARAM_VELOCITY,
        },
        values::RuntimeValue,
        velocity_overshoot::clamp_note_velocity,
    },
    types::ScheduledEvent,
};

/// Canonical MPC 2:1 triplet swing ratio (`2.0 / 3.0`), used across all `Tona` schedulers
/// (`.play`, `.step`, `.melody`, `.degrees`, `.chords`, `.arp`, `.euclid`) so that `swing: 0.5`
/// shifts offbeat 16th steps by `+(1/3) * step_dur` (66.7% triplet shuffle) with zero drift
/// between drum and melodic voices.
pub const SWING_TRIPLET_RATIO: f64 = 2.0 / 3.0;
/// Default quarter-note beat duration of a 16th-note grid slot (`1/16` = `0.25` beats).
const BASE_SIXTEENTH_DUR_BEATS: f64 = 0.25;
/// Maximum step duration (at `time_scale == 1.0`, i.e. `1/8` = `0.50` beats) eligible for swing/groove timing shifts.
const MAX_SWUNG_STEP_DUR_BEATS: f64 = 0.50;
/// Maximum clamped swing amount (`0.75`).
const MAX_SWING_AMOUNT: f64 = 0.75;
/// Grid-alignment tolerance in fractional steps for detecting exact grid / 16th-slot positions.
const GRID_SLOT_EPSILON: f64 = 1e-6;
/// Number of 16th-note slots in one 4/4 groove template cycle.
const GROOVE_TEMPLATE_LEN: usize = 16;

/// Decomposed per-step contributions of a named 16-step groove template (`SPEC.md` §4):
/// - `swing_amount`: built-in odd-step swing amount (in `[0.0, 0.75]`, overridden when explicit `swing` is set).
/// - `micro_offset_beats`: non-swing pocket micro-timing offset in beats (preserved when explicit `swing` is set).
/// - `velocity_mult`: per-16th-slot velocity contour multiplier (preserved when explicit `swing` is set).
#[derive(Debug, Clone, Copy, PartialEq)]
struct GrooveStepParts {
    swing_amount: f64,
    micro_offset_beats: f64,
    velocity_mult: f64,
}

/// Swing timing nudge (in beats) for `grid_slot`: off-beat sub-beat steps (odd `grid_slot`,
/// `step_dur <= max_swung_dur`) are pushed later by `swing.clamp(0.0, 0.75) * depth * step_dur`.
#[inline]
#[must_use]
const fn swing_offset_scaled(
    grid_slot: usize,
    swing: f64,
    step_dur: f64,
    depth: f64,
    max_swung_dur: f64,
) -> f64 {
    if !grid_slot.is_multiple_of(2) && swing > 0.0 && step_dur <= max_swung_dur + GRID_SLOT_EPSILON
    {
        swing.clamp(0.0, MAX_SWING_AMOUNT) * depth * step_dur
    } else {
        0.0
    }
}

const VINTAGE_SWING_VEL: [f64; 16] = [
    1.04, 0.80, 0.90, 0.84, 1.02, 0.78, 0.91, 0.85, 1.03, 0.80, 0.90, 0.84, 1.02, 0.78, 0.92, 0.86,
];
const SWING62_VEL: [f64; 16] = [
    1.05, 0.78, 0.88, 0.82, 1.02, 0.76, 0.90, 0.84, 1.04, 0.78, 0.88, 0.82, 1.02, 0.76, 0.92, 0.85,
];
const SHUFFLE_VEL: [f64; 16] = [
    1.08, 0.72, 0.86, 0.78, 1.04, 0.72, 0.88, 0.80, 1.06, 0.72, 0.86, 0.78, 1.04, 0.72, 0.90, 0.82,
];
const FUNK_TIMING: [f64; 16] = [
    0.0, 0.14, 0.02, 0.18, 0.0, 0.15, -0.02, 0.20, 0.0, 0.14, 0.02, 0.18, 0.0, 0.16, -0.01, 0.22,
];
const FUNK_ODD_MEAN: f64 = 0.17125;
const FUNK_VEL: [f64; 16] = [
    1.10, 0.65, 0.82, 0.92, 1.06, 0.62, 0.85, 0.94, 1.08, 0.65, 0.82, 0.90, 1.05, 0.64, 0.88, 0.95,
];
const DILLA_TIMING: [f64; 16] = [
    0.0, 0.26, 0.05, 0.29, -0.03, 0.27, 0.04, 0.30, 0.0, 0.26, 0.05, 0.28, -0.04, 0.27, 0.06, 0.31,
];
const DILLA_ODD_MEAN: f64 = 0.28125;
const DILLA_VEL: [f64; 16] = [
    1.08, 0.68, 0.78, 0.86, 1.04, 0.66, 0.80, 0.88, 1.06, 0.68, 0.78, 0.85, 1.05, 0.65, 0.82, 0.90,
];
const LAIDBACK_TIMING: [f64; 16] = [
    0.0, 0.05, 0.01, 0.06, 0.02, 0.05, 0.01, 0.06, 0.0, 0.05, 0.01, 0.06, 0.02, 0.05, 0.01, 0.06,
];
const LAIDBACK_ODD_MEAN: f64 = 0.055;
const LAIDBACK_VEL: [f64; 16] = [
    1.04, 0.72, 0.84, 0.78, 1.02, 0.70, 0.86, 0.80, 1.03, 0.72, 0.84, 0.78, 1.01, 0.70, 0.88, 0.82,
];
const CUMBIA_TIMING: [f64; 16] = [
    0.0, 0.10, -0.03, 0.16, 0.0, 0.10, -0.03, 0.18, 0.0, 0.10, -0.03, 0.16, 0.0, 0.12, -0.02, 0.18,
];
const CUMBIA_ODD_MEAN: f64 = 0.1375;
const CUMBIA_VEL: [f64; 16] = [
    1.06, 0.74, 0.95, 0.84, 1.00, 0.74, 0.96, 0.86, 1.05, 0.74, 0.95, 0.84, 1.02, 0.75, 0.98, 0.88,
];
const OUTRUN_VEL: [f64; 16] = [
    1.08, 0.66, 0.86, 0.72, 1.02, 0.64, 0.88, 0.76, 1.05, 0.66, 0.86, 0.72, 1.04, 0.68, 0.92, 0.80,
];
const FRENCH_TOUCH_VEL: [f64; 16] = [
    1.10, 0.62, 0.84, 0.92, 1.06, 0.60, 0.88, 0.94, 1.08, 0.62, 0.84, 0.90, 1.05, 0.64, 0.90, 0.96,
];
const ARP16_VEL: [f64; 16] = [
    1.08, 0.60, 0.84, 0.66, 0.98, 0.58, 0.86, 0.70, 1.04, 0.60, 0.84, 0.66, 1.00, 0.62, 0.90, 0.74,
];

/// Decomposes a named 16-step groove template at `step_base_beats` into `(swing_amount, micro_offset_beats, velocity_mult)`.
#[must_use]
fn groove_template_parts(
    groove_name: &str,
    step_base_beats: f64,
    grid_step_dur: f64,
    time_scale: f64,
) -> GrooveStepParts {
    let scale = time_scale.max(1e-9);
    let sixteenth_dur = BASE_SIXTEENTH_DUR_BEATS / scale;
    let max_swung_dur = MAX_SWUNG_STEP_DUR_BEATS / scale;
    let sixteenth_pos = step_base_beats / sixteenth_dur;
    let rounded_16th = sixteenth_pos.round();
    let on_16th_grid = (sixteenth_pos - rounded_16th).abs() <= GRID_SLOT_EPSILON
        && rounded_16th >= -GRID_SLOT_EPSILON;
    let idx = (rounded_16th.max(0.0) as usize) % GROOVE_TEMPLATE_LEN;
    let allow_timing = grid_step_dur <= max_swung_dur + GRID_SLOT_EPSILON && on_16th_grid;
    let pocket_micro = |table: &[f64; 16], odd_mean: f64| -> f64 {
        if allow_timing {
            let base = if idx.is_multiple_of(2) { 0.0 } else { odd_mean };
            (table[idx] - base) * sixteenth_dur
        } else {
            0.0
        }
    };

    let clean = groove_name
        .trim()
        .trim_start_matches('#')
        .trim_start_matches(':')
        .to_ascii_lowercase();
    match clean.as_str() {
        "vintage_swing" | "swing60" | "swing_60" => GrooveStepParts {
            swing_amount: 0.16,
            micro_offset_beats: 0.0,
            velocity_mult: VINTAGE_SWING_VEL[idx],
        },
        "swing62" | "swing_62" => GrooveStepParts {
            swing_amount: 0.24,
            micro_offset_beats: 0.0,
            velocity_mult: SWING62_VEL[idx],
        },
        "shuffle" | "swing66" | "swing_66" | "triplet" => GrooveStepParts {
            swing_amount: 0.50,
            micro_offset_beats: 0.0,
            velocity_mult: SHUFFLE_VEL[idx],
        },
        "funk" => GrooveStepParts {
            swing_amount: FUNK_ODD_MEAN / SWING_TRIPLET_RATIO,
            micro_offset_beats: pocket_micro(&FUNK_TIMING, FUNK_ODD_MEAN),
            velocity_mult: FUNK_VEL[idx],
        },
        "dilla" | "drunk" | "wonky" => GrooveStepParts {
            swing_amount: DILLA_ODD_MEAN / SWING_TRIPLET_RATIO,
            micro_offset_beats: pocket_micro(&DILLA_TIMING, DILLA_ODD_MEAN),
            velocity_mult: DILLA_VEL[idx],
        },
        "laidback" | "vaporwave" | "demarco" | "slacker" => GrooveStepParts {
            swing_amount: LAIDBACK_ODD_MEAN / SWING_TRIPLET_RATIO,
            micro_offset_beats: pocket_micro(&LAIDBACK_TIMING, LAIDBACK_ODD_MEAN),
            velocity_mult: LAIDBACK_VEL[idx],
        },
        "cumbia" | "latin" => GrooveStepParts {
            swing_amount: CUMBIA_ODD_MEAN / SWING_TRIPLET_RATIO,
            micro_offset_beats: pocket_micro(&CUMBIA_TIMING, CUMBIA_ODD_MEAN),
            velocity_mult: CUMBIA_VEL[idx],
        },
        "outrun" | "synthwave" | "nightdrive" => GrooveStepParts {
            swing_amount: 0.08,
            micro_offset_beats: 0.0,
            velocity_mult: OUTRUN_VEL[idx],
        },
        "french_touch" | "electro" => GrooveStepParts {
            swing_amount: 0.14,
            micro_offset_beats: 0.0,
            velocity_mult: FRENCH_TOUCH_VEL[idx],
        },
        "arp16" | "pulsing" => GrooveStepParts {
            swing_amount: 0.0,
            micro_offset_beats: 0.0,
            velocity_mult: ARP16_VEL[idx],
        },
        _ => GrooveStepParts {
            swing_amount: 0.0,
            micro_offset_beats: 0.0,
            velocity_mult: 1.0,
        },
    }
}

/// Unified single-source-of-truth helper computing `(timing_offset_beats, velocity_multiplier)`
/// for a step at pattern-relative `step_base_beats` on a grid of step size `grid_step_dur`
/// (`SPEC.md` §4, `F6.3`, `F6.5`, `F8.2`).
#[must_use]
pub fn compute_groove_and_swing_at_offset(
    step_base_beats: f64,
    grid_step_dur: f64,
    time_scale: f64,
    explicit_swing: Option<f64>,
    groove_name: Option<&str>,
) -> (f64, f64) {
    let scale = time_scale.max(1e-9);
    let max_swung_dur = MAX_SWUNG_STEP_DUR_BEATS / scale;
    let parts = groove_name.map_or(
        GrooveStepParts {
            swing_amount: 0.0,
            micro_offset_beats: 0.0,
            velocity_mult: 1.0,
        },
        |g| groove_template_parts(g, step_base_beats, grid_step_dur, scale),
    );
    let effective_swing = explicit_swing.unwrap_or(parts.swing_amount);
    let swing_dt = if grid_step_dur > 0.0 && grid_step_dur <= max_swung_dur + GRID_SLOT_EPSILON {
        let grid_pos = step_base_beats / grid_step_dur;
        let rounded_grid = grid_pos.round();
        let on_grid = (grid_pos - rounded_grid).abs() <= GRID_SLOT_EPSILON
            && rounded_grid >= -GRID_SLOT_EPSILON;
        if on_grid {
            let grid_slot = rounded_grid.max(0.0) as usize;
            swing_offset_scaled(
                grid_slot,
                effective_swing,
                grid_step_dur,
                SWING_TRIPLET_RATIO,
                max_swung_dur,
            )
        } else {
            0.0
        }
    } else {
        0.0
    };
    (swing_dt + parts.micro_offset_beats, parts.velocity_mult)
}

/// Returns true if an event type represents a playable musical event.
#[must_use]
pub fn is_musical_event_type(ev_type: &str) -> bool {
    matches!(
        ev_type,
        EVENT_NOTE_ON
            | EVENT_PLAY_CHORD
            | EVENT_CHORDS
            | EVENT_STEP
            | EVENT_TRIGGER
            | EVENT_NOTE_GLIDE
    )
}

/// Derives a deterministic 64-bit PRNG seed for a track identifier using FNV-1a.
#[must_use]
pub fn track_seed(target_id: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in target_id.as_bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    if hash == 0 {
        0x9e37_79b9_7f4a_7c15
    } else {
        hash
    }
}

/// Deterministic Gaussian random number generator based on `fast_rands::StdRand`
/// implementing the Box-Muller transform.
#[derive(Debug, Clone)]
pub struct TrackGaussianRng {
    rng: StdRand,
    spare_gaussian: Option<f64>,
}

impl TrackGaussianRng {
    /// Creates a new Gaussian generator from a 64-bit seed.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self {
            rng: StdRand::with_seed(seed),
            spare_gaussian: None,
        }
    }

    /// Returns a uniform pseudo-random number in `(0.0, 1.0]`.
    pub fn next_f64(&mut self) -> f64 {
        let val = self.rng.next();
        let f = (val as f64) / (u64::MAX as f64);
        if f <= 0.0 {
            1e-12
        } else if f > 1.0 {
            1.0
        } else {
            f
        }
    }

    /// Returns a standard Gaussian random variable `Z ~ N(0, 1)` via Box-Muller.
    pub fn next_gaussian(&mut self) -> f64 {
        if let Some(val) = self.spare_gaussian.take() {
            return val;
        }
        let u1 = self.next_f64();
        let u2 = self.next_f64();
        let r = (-2.0 * u1.ln()).sqrt();
        let theta = core::f64::consts::TAU * u2;
        let z0 = r * theta.cos();
        let z1 = r * theta.sin();
        self.spare_gaussian = Some(z1);
        z0
    }

    /// Returns a uniform random variable in `[-1.0, 1.0]`.
    pub fn next_bipolar(&mut self) -> f64 {
        self.next_f64() * 2.0 - 1.0
    }
}

const SCOPE_MARKER_BEFORE_OFFSET: &str = "__before_loop_offset";
const SCOPE_MARKER_PRE_SEC_PREFIX: &str = "__pre_sec_";
const SCOPE_MARKER_PRE_SUB_WIN_PREFIX: &str = "__pre_sub_win_";
const SCOPE_MARKER_PRE_EVERY_WIN_PREFIX: &str = "__pre_every_win_";

/// Active beat window `[floor_beat, ceiling_beat)` for scoped track humanization.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HumanizeWindow {
    /// Inclusive lower beat boundary of the active section or sub-block.
    pub floor_beat: f64,
    /// Optional exclusive upper beat boundary (`Some(offset + dur)` inside sections/sub-blocks).
    pub ceiling_beat: Option<f64>,
}

/// Returns true if an event is within the active section or sub-block window (`time_in_beats >= current_loop_offset`).
#[inline]
fn is_in_active_scope(ev: &ScheduledEvent) -> bool {
    !ev.params.contains_key(SCOPE_MARKER_BEFORE_OFFSET)
        && !ev.params.keys().any(|k| {
            k.starts_with(SCOPE_MARKER_PRE_SEC_PREFIX)
                || k.starts_with(SCOPE_MARKER_PRE_SUB_WIN_PREFIX)
                || k.starts_with(SCOPE_MARKER_PRE_EVERY_WIN_PREFIX)
        })
}

/// Clamps a humanized musical event timestamp so negative micro-timing jitter on step 0 never
/// pushes a downbeat note/chord before song start (`0.0`) or before its enclosing section/loop
/// boundary (`floor_beat`), which would otherwise cause the runtime partition-point cursor and
/// section arrangement filters to drop the downbeat event (`F6.4`).
#[inline]
#[must_use]
pub const fn clamp_humanized_event_time(raw_time_beats: f64, floor_beat: f64) -> f64 {
    raw_time_beats.max(floor_beat.max(0.0))
}

/// Jitters note-on timestamps by Gaussian random offsets, clamping against `0.0`.
///
/// Displaces timestamps by offsets Δt ∈ [-`timing_beats`, +`timing_beats`]
/// (with σ = `timing_beats` / 3.0) and velocity by ±`velocity_spread` using `fast_rands` PRNG seeded per track.
pub fn humanize_scheduled_events(
    target_id: &str,
    timing_beats: f64,
    velocity_spread: f64,
    bpm: f64,
    events: &mut [ScheduledEvent],
) {
    humanize_scheduled_events_with_floor(
        target_id,
        timing_beats,
        velocity_spread,
        bpm,
        0.0,
        events,
    );
}

/// Jitters note-on timestamps by Gaussian random offsets, clamping timestamps to at least
/// `floor_beat.max(0.0)` so humanized downbeats at song or section start are never dropped (`F6.4`).
pub fn humanize_scheduled_events_with_floor(
    target_id: &str,
    timing_beats: f64,
    velocity_spread: f64,
    bpm: f64,
    floor_beat: f64,
    events: &mut [ScheduledEvent],
) {
    humanize_scheduled_events_in_window(
        target_id,
        timing_beats,
        velocity_spread,
        bpm,
        HumanizeWindow {
            floor_beat,
            ceiling_beat: None,
        },
        events,
    );
}

/// Jitters musical events of `target_id` strictly within `window`, clamping downbeat jitter to
/// `window.floor_beat.max(0.0)` while leaving events from earlier or later sections untouched.
pub fn humanize_scheduled_events_in_window(
    target_id: &str,
    timing_beats: f64,
    velocity_spread: f64,
    _bpm: f64,
    window: HumanizeWindow,
    events: &mut [ScheduledEvent],
) {
    if timing_beats <= 0.0 && velocity_spread <= 0.0 {
        return;
    }
    let seed = track_seed(target_id);
    let mut rng = TrackGaussianRng::new(seed);
    let sigma_beats = timing_beats / 3.0;

    for ev in events.iter_mut() {
        if ev.target_id != target_id || !is_in_active_scope(ev) {
            continue;
        }
        if !is_musical_event_type(&ev.event_type) {
            continue;
        }
        let existing_nominal_time = ev
            .params
            .get(PARAM_NOMINAL_TIME)
            .and_then(serde_json::Value::as_f64);
        let ref_time = existing_nominal_time.unwrap_or(ev.time_in_beats);
        if ref_time < window.floor_beat - GRID_SLOT_EPSILON {
            continue;
        }
        if window
            .ceiling_beat
            .is_some_and(|end_beat| ref_time >= end_beat - GRID_SLOT_EPSILON)
        {
            continue;
        }

        // 1. Micro-timing Gaussian jitter anchored to nominal time
        if timing_beats > 0.0 {
            let nominal_time = if let Some(nt) = existing_nominal_time {
                nt
            } else {
                ev.params.insert(
                    PARAM_NOMINAL_TIME.to_string(),
                    serde_json::Value::from(ev.time_in_beats),
                );
                ev.time_in_beats
            };
            let z = rng.next_gaussian();
            let dt_beats = (z * sigma_beats).clamp(-timing_beats, timing_beats);
            ev.time_in_beats =
                clamp_humanized_event_time(nominal_time + dt_beats, window.floor_beat);
        }

        // 2. Velocity spread anchored to nominal velocity
        if velocity_spread > 0.0 {
            let nominal_vel = if let Some(nv) = ev
                .params
                .get(PARAM_NOMINAL_VEL)
                .and_then(serde_json::Value::as_f64)
            {
                nv
            } else {
                let v = ev
                    .params
                    .get(PARAM_VELOCITY)
                    .or_else(|| ev.params.get(PARAM_VEL))
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(DEFAULT_VELOCITY);
                ev.params
                    .insert(PARAM_NOMINAL_VEL.to_string(), serde_json::Value::from(v));
                v
            };
            let dv = rng.next_bipolar() * velocity_spread;
            let new_vel = clamp_note_velocity(nominal_vel + dv);
            ev.params
                .insert(PARAM_VELOCITY.to_string(), serde_json::Value::from(new_vel));
            if ev.params.contains_key(PARAM_VEL) {
                ev.params
                    .insert(PARAM_VEL.to_string(), serde_json::Value::from(new_vel));
            }
        }
    }
}

/// Nudges all musical event timestamps of a track by a fixed offset in beats.
///
/// Displaces all note-on, chord, step, and trigger events of `target_id` by `offset_beats`.
pub fn nudge_scheduled_events(target_id: &str, offset_beats: f64, events: &mut [ScheduledEvent]) {
    if offset_beats.abs() < 1e-9 {
        return;
    }
    for ev in events.iter_mut() {
        if ev.target_id != target_id || !is_in_active_scope(ev) {
            continue;
        }
        if !is_musical_event_type(&ev.event_type) {
            continue;
        }
        let nominal_time = if let Some(nt) = ev
            .params
            .get(PARAM_NOMINAL_TIME)
            .and_then(serde_json::Value::as_f64)
        {
            nt
        } else {
            ev.params.insert(
                PARAM_NOMINAL_TIME.to_string(),
                serde_json::json!(ev.time_in_beats),
            );
            ev.time_in_beats
        };
        ev.time_in_beats = (nominal_time + offset_beats).max(0.0);
    }
}

/// Scales and offsets nominal velocity across all musical events of a target track.
pub fn scale_velocity_scheduled_events(
    target_id: &str,
    scale: f64,
    offset: f64,
    events: &mut [ScheduledEvent],
) {
    for ev in events.iter_mut() {
        if ev.target_id != target_id || !is_in_active_scope(ev) {
            continue;
        }
        if !is_musical_event_type(&ev.event_type) {
            continue;
        }
        let nominal_vel = if let Some(nv) = ev
            .params
            .get(PARAM_NOMINAL_VEL)
            .and_then(serde_json::Value::as_f64)
        {
            nv
        } else {
            let v = ev
                .params
                .get(PARAM_VELOCITY)
                .or_else(|| ev.params.get(PARAM_VEL))
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(DEFAULT_VELOCITY);
            ev.params
                .insert(PARAM_NOMINAL_VEL.to_string(), serde_json::json!(v));
            v
        };
        let new_vel = clamp_note_velocity(nominal_vel * scale + offset);
        ev.params
            .insert(PARAM_VELOCITY.to_string(), serde_json::json!(new_vel));
        if ev.params.contains_key(PARAM_VEL) {
            ev.params
                .insert(PARAM_VEL.to_string(), serde_json::json!(new_vel));
        }
    }
}

/// Ramps velocity from `from_vel` to `to_vel` across all musical events of a target track.
pub fn ramp_velocity_scheduled_events(
    target_id: &str,
    from_vel: f64,
    to_vel: f64,
    curve_tag: Option<&str>,
    events: &mut [ScheduledEvent],
) {
    let mut min_t = f64::MAX;
    let mut max_t = f64::MIN;
    for ev in events.iter() {
        if ev.target_id == target_id
            && is_in_active_scope(ev)
            && is_musical_event_type(&ev.event_type)
        {
            min_t = min_t.min(ev.time_in_beats);
            max_t = max_t.max(ev.time_in_beats);
        }
    }
    if min_t >= max_t {
        scale_velocity_scheduled_events(target_id, 0.0, from_vel, events);
        return;
    }

    let delta_t = max_t - min_t;
    for ev in events.iter_mut() {
        if ev.target_id != target_id || !is_in_active_scope(ev) {
            continue;
        }
        if !is_musical_event_type(&ev.event_type) {
            continue;
        }
        if !ev.params.contains_key(PARAM_NOMINAL_VEL) {
            let v = ev
                .params
                .get(PARAM_VELOCITY)
                .or_else(|| ev.params.get(PARAM_VEL))
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(DEFAULT_VELOCITY);
            ev.params
                .insert(PARAM_NOMINAL_VEL.to_string(), serde_json::json!(v));
        }
        let alpha = ((ev.time_in_beats - min_t) / delta_t).clamp(0.0, 1.0);
        let weight = match curve_tag {
            Some("#exp" | "exp") => alpha * alpha,
            Some("#smooth" | "smooth") => alpha * alpha * (3.0 - 2.0 * alpha),
            Some("#step" | "step") => {
                if alpha < 0.5 {
                    0.0
                } else {
                    1.0
                }
            }
            _ => alpha,
        };
        let new_vel = clamp_note_velocity(from_vel + weight * (to_vel - from_vel));
        ev.params
            .insert(PARAM_VELOCITY.to_string(), serde_json::json!(new_vel));
        if ev.params.contains_key(PARAM_VEL) {
            ev.params
                .insert(PARAM_VEL.to_string(), serde_json::json!(new_vel));
        }
    }
}

/// Compresses or expands the dynamic range of nominal velocities into `[min_vel, max_vel]`.
pub fn compress_dynamics_scheduled_events(
    target_id: &str,
    min_vel: f64,
    max_vel: f64,
    events: &mut [ScheduledEvent],
) {
    let span = (max_vel - min_vel).abs();
    let base = min_vel.min(max_vel);
    for ev in events.iter_mut() {
        if ev.target_id != target_id || !is_in_active_scope(ev) {
            continue;
        }
        if !is_musical_event_type(&ev.event_type) {
            continue;
        }
        let nominal_vel = if let Some(nv) = ev
            .params
            .get(PARAM_NOMINAL_VEL)
            .and_then(serde_json::Value::as_f64)
        {
            nv
        } else {
            let v = ev
                .params
                .get(PARAM_VELOCITY)
                .or_else(|| ev.params.get(PARAM_VEL))
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(DEFAULT_VELOCITY);
            ev.params
                .insert(PARAM_NOMINAL_VEL.to_string(), serde_json::json!(v));
            v
        };
        let new_vel = clamp_note_velocity(base + nominal_vel.clamp(0.0, 1.0) * span);
        ev.params
            .insert(PARAM_VELOCITY.to_string(), serde_json::json!(new_vel));
        if ev.params.contains_key(PARAM_VEL) {
            ev.params
                .insert(PARAM_VEL.to_string(), serde_json::json!(new_vel));
        }
    }
}

/// Applies periodic accents on every N-th musical event.
pub fn accent_scheduled_events(
    target_id: &str,
    every_n: usize,
    boost: f64,
    events: &mut [ScheduledEvent],
) {
    if every_n == 0 {
        return;
    }
    let mut idx = 0;
    for ev in events.iter_mut() {
        if ev.target_id != target_id || !is_in_active_scope(ev) {
            continue;
        }
        if !is_musical_event_type(&ev.event_type) {
            continue;
        }
        let nominal_vel = if let Some(nv) = ev
            .params
            .get(PARAM_NOMINAL_VEL)
            .and_then(serde_json::Value::as_f64)
        {
            nv
        } else {
            let v = ev
                .params
                .get(PARAM_VELOCITY)
                .or_else(|| ev.params.get(PARAM_VEL))
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(DEFAULT_VELOCITY);
            ev.params
                .insert(PARAM_NOMINAL_VEL.to_string(), serde_json::json!(v));
            v
        };
        if idx % every_n == 0 {
            let new_vel = clamp_note_velocity(nominal_vel * boost);
            ev.params
                .insert(PARAM_VELOCITY.to_string(), serde_json::json!(new_vel));
            if ev.params.contains_key(PARAM_VEL) {
                ev.params
                    .insert(PARAM_VEL.to_string(), serde_json::json!(new_vel));
            }
        }
        idx += 1;
    }
}

/// Applies micro-timing jitter and velocity spread across an array pattern.
#[must_use]
pub fn humanize_array(
    arr: &[RuntimeValue],
    timing_beats: f64,
    velocity_spread: f64,
    rng: &mut TrackGaussianRng,
) -> Vec<RuntimeValue> {
    let sigma_beats = timing_beats / 3.0;
    arr.iter()
        .map(|item| {
            if super::pattern_transforms::is_rest_or_tie_item(item) {
                return item.clone();
            }
            let dt = if timing_beats > 0.0 {
                (rng.next_gaussian() * sigma_beats).clamp(-timing_beats, timing_beats)
            } else {
                0.0
            };
            let dv = if velocity_spread > 0.0 {
                rng.next_bipolar() * velocity_spread
            } else {
                0.0
            };
            match item {
                RuntimeValue::ParamLocked { base, params } => {
                    let mut new_params = params.clone();
                    if dt.abs() > 1e-6 {
                        let existing_nudge =
                            new_params.get("nudge").map_or(0.0, RuntimeValue::as_f64);
                        new_params.insert(
                            "nudge".to_string(),
                            RuntimeValue::Number(existing_nudge + dt),
                        );
                    }
                    if dv.abs() > 1e-6 {
                        let base_default = match base.as_ref() {
                            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                                crate::evaluator::constants::glyph_velocity(s.trim())
                                    .unwrap_or(DEFAULT_VELOCITY)
                            }
                            _ => DEFAULT_VELOCITY,
                        };
                        let existing_vel = new_params
                            .get("vel")
                            .or_else(|| new_params.get("velocity"))
                            .map_or(base_default, RuntimeValue::as_f64);
                        new_params.remove("velocity");
                        new_params.insert(
                            "vel".to_string(),
                            RuntimeValue::Number(clamp_note_velocity(existing_vel + dv)),
                        );
                    }
                    RuntimeValue::ParamLocked {
                        base: base.clone(),
                        params: new_params,
                    }
                }
                RuntimeValue::Number(n) => {
                    let mut p = HashMap::new();
                    if dt.abs() > 1e-6 {
                        p.insert("nudge".to_string(), RuntimeValue::Number(dt));
                    }
                    if dv.abs() > 1e-6 {
                        p.insert(
                            "vel".to_string(),
                            RuntimeValue::Number(clamp_note_velocity(DEFAULT_VELOCITY + dv)),
                        );
                    }
                    if p.is_empty() {
                        RuntimeValue::Number(*n)
                    } else {
                        RuntimeValue::ParamLocked {
                            base: alloc::boxed::Box::new(RuntimeValue::Number(*n)),
                            params: p,
                        }
                    }
                }
                other => {
                    let mut p = HashMap::new();
                    if dt.abs() > 1e-6 {
                        p.insert("nudge".to_string(), RuntimeValue::Number(dt));
                    }
                    if dv.abs() > 1e-6 {
                        let base_vel = match other {
                            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                                crate::evaluator::constants::glyph_velocity(s.trim())
                                    .unwrap_or(DEFAULT_VELOCITY)
                            }
                            _ => DEFAULT_VELOCITY,
                        };
                        p.insert(
                            "vel".to_string(),
                            RuntimeValue::Number(clamp_note_velocity(base_vel + dv)),
                        );
                    }
                    if p.is_empty() {
                        other.clone()
                    } else {
                        RuntimeValue::ParamLocked {
                            base: alloc::boxed::Box::new(other.clone()),
                            params: p,
                        }
                    }
                }
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_track_seed_different_targets() {
        let s_lead = track_seed("lead");
        let s_kick = track_seed("kick");
        let s_pad = track_seed("pad");
        assert_ne!(s_lead, s_kick);
        assert_ne!(s_lead, s_pad);
        assert_ne!(s_kick, s_pad);
        assert_ne!(s_lead, 0);
    }

    #[test]
    fn test_track_gaussian_rng_distribution() {
        let mut rng = TrackGaussianRng::new(0x1234_5678);
        let n = 2000;
        let mut sum = 0.0;
        let mut sum_sq = 0.0;
        for _ in 0..n {
            let z = rng.next_gaussian();
            sum += z;
            sum_sq += z * z;
        }
        let mean = sum / (n as f64);
        let variance = (sum_sq / (n as f64)) - (mean * mean);
        let std_dev = variance.sqrt();
        assert!(mean.abs() < 0.1, "mean was {mean}");
        assert!((std_dev - 1.0).abs() < 0.1, "std_dev was {std_dev}");
    }

    #[test]
    fn test_humanize_with_floor_preserves_prior_section_events_bit_identically() {
        let mut events = alloc::vec![
            ScheduledEvent {
                time_in_beats: 0.0,
                target_id: "keys".to_string(),
                event_type: EVENT_NOTE_ON.to_string(),
                params: HashMap::from([("velocity".to_string(), serde_json::json!(0.8))]),
                source_spans: Vec::new(),
            },
            ScheduledEvent {
                time_in_beats: 1.0,
                target_id: "keys".to_string(),
                event_type: EVENT_NOTE_ON.to_string(),
                params: HashMap::from([("velocity".to_string(), serde_json::json!(0.8))]),
                source_spans: Vec::new(),
            },
            ScheduledEvent {
                time_in_beats: 4.0,
                target_id: "keys".to_string(),
                event_type: EVENT_NOTE_ON.to_string(),
                params: HashMap::from([("velocity".to_string(), serde_json::json!(0.8))]),
                source_spans: Vec::new(),
            },
            ScheduledEvent {
                time_in_beats: 5.0,
                target_id: "keys".to_string(),
                event_type: EVENT_NOTE_ON.to_string(),
                params: HashMap::from([("velocity".to_string(), serde_json::json!(0.8))]),
                source_spans: Vec::new(),
            },
        ];
        humanize_scheduled_events_with_floor("keys", 0.04, 0.08, 120.0, 4.0, &mut events);
        assert_eq!(events[0].time_in_beats.to_bits(), 0.0_f64.to_bits());
        assert_eq!(events[1].time_in_beats.to_bits(), 1.0_f64.to_bits());
        assert!(events[2].time_in_beats >= 4.0 && events[2].time_in_beats <= 4.04 + 1e-9);
        assert!((events[3].time_in_beats - 5.0).abs() <= 0.04 + 1e-9);
    }
}
