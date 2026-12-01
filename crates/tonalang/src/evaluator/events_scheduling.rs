//! Parameter automation, filter sweeping, sidechain ducking, and tempo scheduling.

use alloc::{string::ToString, vec::Vec};

use hashbrown::HashMap;

use crate::{
    evaluator::{
        constants::{
            EVENT_AUTOMATE, EVENT_NOTE_ON, EVENT_SIDECHAIN, PARAM_CURVE, PARAM_DEPTH,
            PARAM_DURATION_BEATS, PARAM_END_BEAT, PARAM_FROM, PARAM_NOTE, PARAM_PARAMETER,
            PARAM_START_BEAT, PARAM_TARGET_ID, PARAM_TO, PARAM_VELOCITY,
        },
        velocity_overshoot::clamp_note_velocity,
    },
    types::ScheduledEvent,
};

/// Describes an automation curve segment: a value ramp from `from` to `to`
/// spanning `duration_beats`, shaped by the named `curve` (e.g. linear/exp).
#[derive(Debug, Clone, Copy)]
pub struct AutomationCurve<'a> {
    pub from: f64,
    pub to: f64,
    pub duration_beats: f64,
    pub curve: &'a str,
}

/// Describes a frequency ramp for a filter sweep: `from_hz` to `to_hz` over
/// `duration_beats`. Unlike [`AutomationCurve`] it carries no curve shape,
/// matching the event schema emitted for filter sweeps.
#[derive(Debug, Clone, Copy)]
pub struct FrequencyRamp {
    pub from_hz: f64,
    pub to_hz: f64,
    pub duration_beats: f64,
}

/// Describes a single note to schedule: pitch, length and velocity.
#[derive(Debug, Clone, Copy)]
pub struct NoteSpec {
    pub note: f64,
    pub duration_beats: f64,
    pub velocity: f64,
}

/// Schedules a parameter automation curve.
pub fn schedule_automation(
    target_id: &str,
    param_name: &str,
    curve: AutomationCurve<'_>,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let AutomationCurve {
        from: from_val,
        to: to_val,
        duration_beats,
        curve: curve_shape,
    } = curve;
    let start_time = current_loop_offset;
    let end_time = start_time + duration_beats;

    let mut params = HashMap::new();
    params.insert(PARAM_TARGET_ID.to_string(), serde_json::json!(target_id));
    params.insert(PARAM_PARAMETER.to_string(), serde_json::json!(param_name));
    params.insert(PARAM_FROM.to_string(), serde_json::json!(from_val));
    params.insert(PARAM_TO.to_string(), serde_json::json!(to_val));
    params.insert(PARAM_START_BEAT.to_string(), serde_json::json!(start_time));
    params.insert(PARAM_END_BEAT.to_string(), serde_json::json!(end_time));
    params.insert(PARAM_CURVE.to_string(), serde_json::json!(curve_shape));

    events.push(ScheduledEvent {
        time_in_beats: start_time,
        target_id: target_id.to_string(),
        event_type: EVENT_AUTOMATE.to_string(),
        params,
        source_spans: alloc::vec::Vec::new(),
    });
    *max_duration = max_duration.max(end_time);
}

/// Schedules a standard note-on event on a target node.
pub fn schedule_note_on(
    target_id: &str,
    time_in_beats: f64,
    note: NoteSpec,
    extra_params: Option<HashMap<alloc::string::String, serde_json::Value>>,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let NoteSpec {
        note,
        duration_beats,
        velocity,
    } = note;
    let extra_len = extra_params.as_ref().map_or(0, |e| e.len());
    let mut params = HashMap::with_capacity(3 + extra_len);
    params.insert(PARAM_NOTE.to_string(), serde_json::json!(note));
    params.insert(
        PARAM_DURATION_BEATS.to_string(),
        serde_json::json!(duration_beats),
    );
    params.insert(PARAM_VELOCITY.to_string(), serde_json::json!(velocity));
    if let Some(extra) = extra_params {
        params.extend(extra);
    }
    events.push(ScheduledEvent {
        time_in_beats,
        target_id: target_id.to_string(),
        event_type: EVENT_NOTE_ON.to_string(),
        params,
        source_spans: alloc::vec::Vec::new(),
    });
    *max_duration = max_duration.max(time_in_beats + duration_beats);
}

/// Groove Profile for micro-timing displacements and humanized dynamics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrooveProfile {
    Swing54,
    VintageSwing,
    DillaLazy,
    LaidbackSnare,
    QuintupletSwing,
    AcidPush,
}

impl GrooveProfile {
    /// Resolves a groove-profile name (and its aliases) to a [`GrooveProfile`].
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let clean = name.trim().trim_start_matches('#').to_ascii_lowercase();
        match clean.as_str() {
            "swing_54" | "swing54" => Some(Self::Swing54),
            "vintage_swing" | "swing_60" | "swing60" => Some(Self::VintageSwing),
            "dilla" | "dilla_lazy" | "lazy" => Some(Self::DillaLazy),
            "laidback" | "laidback_snare" => Some(Self::LaidbackSnare),
            "quintuplet" | "5tuple" => Some(Self::QuintupletSwing),
            "acid" | "acid_push" => Some(Self::AcidPush),
            _ => None,
        }
    }

    /// Returns (`timing_offset_in_beats`, `velocity_multiplier`)
    #[must_use]
    pub fn apply(&self, beat_in_bar: f64, depth: f64) -> (f64, f64) {
        let sixteenth_idx = ((beat_in_bar * 4.0).floor() as usize) % 16;
        let is_offbeat_16th = sixteenth_idx % 2 == 1;
        let is_backbeat = sixteenth_idx == 4 || sixteenth_idx == 12;

        match self {
            Self::Swing54 => {
                if is_offbeat_16th {
                    (0.020 * depth, 0.95)
                } else {
                    (0.0, 1.05)
                }
            }
            Self::VintageSwing => {
                if is_offbeat_16th {
                    (0.040 * depth, 0.92)
                } else {
                    (0.0, 1.08)
                }
            }
            Self::DillaLazy => {
                if is_backbeat {
                    (0.035 * depth, 0.90)
                } else if is_offbeat_16th {
                    (0.025 * depth, 0.88)
                } else {
                    (-0.010 * depth, 1.02)
                }
            }
            Self::LaidbackSnare => {
                if is_backbeat {
                    (0.045 * depth, 0.95)
                } else {
                    (0.0, 1.0)
                }
            }
            Self::QuintupletSwing => {
                if is_offbeat_16th {
                    (0.050 * depth, 0.90)
                } else {
                    (0.0, 1.0)
                }
            }
            Self::AcidPush => {
                if is_offbeat_16th {
                    (-0.015 * depth, 1.10)
                } else {
                    (0.0, 1.0)
                }
            }
        }
    }
}

/// Schedules a note-on event with active groove micro-timing and velocity adjustments.
pub fn schedule_note_on_with_groove(
    target_id: &str,
    time_in_beats: f64,
    note: NoteSpec,
    groove: Option<(GrooveProfile, f64)>,
    extra_params: Option<HashMap<alloc::string::String, serde_json::Value>>,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let (time_offset, vel_mult) = if let Some((profile, depth)) = groove {
        let beat_in_bar = time_in_beats % 4.0;
        profile.apply(beat_in_bar, depth)
    } else {
        (0.0, 1.0)
    };

    let grooved_time = (time_in_beats + time_offset).max(0.0);
    let grooved_vel = clamp_note_velocity(note.velocity * vel_mult);
    let duration_beats = note.duration_beats;

    schedule_note_on(
        target_id,
        grooved_time,
        NoteSpec {
            velocity: grooved_vel,
            ..note
        },
        extra_params,
        events,
        max_duration,
    );
    *max_duration = max_duration.max(grooved_time + duration_beats);
}

/// Schedules low-pass / high-pass filter frequency sweeps.
pub fn schedule_filter_sweep(
    target_id: &str,
    param_name: &str,
    ramp: FrequencyRamp,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let FrequencyRamp {
        from_hz,
        to_hz,
        duration_beats,
    } = ramp;
    let start_time = current_loop_offset;
    let end_time = start_time + duration_beats;

    let mut params = HashMap::new();
    params.insert(PARAM_TARGET_ID.to_string(), serde_json::json!(target_id));
    params.insert(PARAM_PARAMETER.to_string(), serde_json::json!(param_name));
    params.insert(PARAM_FROM.to_string(), serde_json::json!(from_hz));
    params.insert(PARAM_TO.to_string(), serde_json::json!(to_hz));
    params.insert(PARAM_START_BEAT.to_string(), serde_json::json!(start_time));
    params.insert(PARAM_END_BEAT.to_string(), serde_json::json!(end_time));

    events.push(ScheduledEvent {
        time_in_beats: start_time,
        target_id: target_id.to_string(),
        event_type: EVENT_AUTOMATE.to_string(),
        params,
        source_spans: alloc::vec::Vec::new(),
    });
    *max_duration = max_duration.max(end_time);
}

/// Schedules dynamic sidechain ducking.
pub fn schedule_sidechain(
    target_id: &str,
    depth: f64,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
) {
    let mut params = HashMap::new();
    params.insert(PARAM_TARGET_ID.to_string(), serde_json::json!(target_id));
    params.insert(PARAM_DEPTH.to_string(), serde_json::json!(depth));

    events.push(ScheduledEvent {
        time_in_beats: current_loop_offset,
        target_id: target_id.to_string(),
        event_type: EVENT_SIDECHAIN.to_string(),
        params,
        source_spans: alloc::vec::Vec::new(),
    });
}

/// Schedules a tempo/BPM ramp across bars.
pub fn schedule_tempo_ramp(
    from_bpm: f64,
    to_bpm: f64,
    duration_beats: f64,
    current_loop_offset: f64,
    events: &mut Vec<ScheduledEvent>,
    max_duration: &mut f64,
) {
    let start_time = current_loop_offset;
    let end_time = start_time + duration_beats;

    let mut params = HashMap::new();
    params.insert(PARAM_TARGET_ID.to_string(), serde_json::json!("transport"));
    params.insert(PARAM_PARAMETER.to_string(), serde_json::json!("bpm"));
    params.insert(PARAM_FROM.to_string(), serde_json::json!(from_bpm));
    params.insert(PARAM_TO.to_string(), serde_json::json!(to_bpm));
    params.insert(PARAM_START_BEAT.to_string(), serde_json::json!(start_time));
    params.insert(PARAM_END_BEAT.to_string(), serde_json::json!(end_time));

    events.push(ScheduledEvent {
        time_in_beats: start_time,
        target_id: "transport".to_string(),
        event_type: EVENT_AUTOMATE.to_string(),
        params,
        source_spans: alloc::vec::Vec::new(),
    });
    *max_duration = max_duration.max(end_time);
}
