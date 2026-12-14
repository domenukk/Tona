//! Section morphing: a musical, phrase-aware transition from one section ("outgoing") into the
//! next ("incoming") over a window of bars.
//!
//! The same planner drives compile-time morphs (`section #b(..., morph: 4.bars)`) and live
//! morphs (`AudioRuntime::morph_to_section`), so a morph sounds identical in a render and on
//! stage. Inside the window:
//! - Both sections are laid onto one beat grid whose tempo glides from the outgoing tempo to the
//!   incoming one ([`MorphPlan`]), so their beats coincide instead of flamming; the incoming
//!   section and everything after it follow the glided window seamlessly.
//! - Instruments that play in only one of the two sections cross-fade with equal-power gains
//!   applied to note velocities (each note is played softer or louder, like a player would).
//! - Instruments that play in both hand over at the bar line nearest the middle of the window,
//!   so a part never doubles or drops a beat.
//! - Parameters automated by both sections glide from the outgoing value at the start of the
//!   window to the incoming value at its end with one ramp.

use alloc::{string::String, vec::Vec};
use core::fmt;

use hashbrown::HashSet;
use serde::{Deserialize, Serialize};

use crate::{
    automation_shape::AutomationShape,
    evaluator::constants::EVENT_PLAY_CHORD,
    types::{
        ScheduledEvent,
        constants::{
            EVENT_AUTOMATE, EVENT_NOTE_ON, PARAM_CUTOFF, PARAM_DURATION_BEATS, PARAM_FREQ,
            PARAM_FREQUENCY, PARAM_VELOCITY,
        },
    },
};

mod glides;
mod live;
mod tempo;

use glides::ParameterGlides;
pub use live::{
    LiveMorphRequest, LiveMorphTimeline, LocalGrid, MorphSpan, SectionMap, clean_section_name,
    local_grid_at, splice_live_morph,
};
pub use tempo::MorphPlan;

/// Velocity of a note event that does not state one (matches the runtime's note default).
pub const DEFAULT_NOTE_VELOCITY: f64 = 0.8;
/// Cross-fade gain below which a fading note is dropped instead of played inaudibly (−20 dB).
pub const MIN_AUDIBLE_FADE_GAIN: f64 = 0.1;
/// Parameters that glide evenly per octave during a morph.
const FREQUENCY_PARAMETERS: [&str; 3] = [PARAM_CUTOFF, PARAM_FREQ, PARAM_FREQUENCY];
/// Tolerance for beat comparisons.
const BEAT_EPSILON: f64 = 1e-6;

/// Shape of the morph's progress (gains and tempo) through its window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MorphCurve {
    /// Even progress.
    Linear,
    /// Slow start and finish, fast middle (smoothstep).
    #[default]
    SCurve,
}

impl MorphCurve {
    /// Canonical script name of [`Self::Linear`].
    pub const LINEAR_NAME: &'static str = "linear";
    /// Canonical script name of [`Self::SCurve`].
    pub const SCURVE_NAME: &'static str = "scurve";

    /// Parses `#linear` / `#scurve`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name
            .trim()
            .trim_start_matches('#')
            .to_ascii_lowercase()
            .as_str()
        {
            Self::LINEAR_NAME => Some(Self::Linear),
            Self::SCURVE_NAME => Some(Self::SCurve),
            _ => None,
        }
    }

    /// Canonical script name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Linear => Self::LINEAR_NAME,
            Self::SCurve => Self::SCURVE_NAME,
        }
    }

    /// Shaped progress for linear progress `p` (`0..=1`).
    #[must_use]
    pub fn shape(self, p: f64) -> f64 {
        let p = p.clamp(0.0, 1.0);
        match self {
            Self::Linear => p,
            Self::SCurve => p * p * (3.0 - 2.0 * p),
        }
    }

    /// Automation shape used for parameter glides of `parameter`.
    fn automation_shape(self, parameter: &str) -> AutomationShape {
        if FREQUENCY_PARAMETERS.contains(&parameter) {
            AutomationShape::Exponential
        } else {
            match self {
                Self::Linear => AutomationShape::Linear,
                Self::SCurve => AutomationShape::SCurve,
            }
        }
    }
}

/// Tempo of both sections as section time scales (section beats per song beat; `1` plays at
/// the song tempo).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MorphTempo {
    /// Time scale of the section being left.
    pub outgoing: f64,
    /// Time scale of the section being entered.
    pub incoming: f64,
}

impl MorphTempo {
    /// Both sections at the song tempo.
    pub const SONG_TEMPO: Self = Self {
        outgoing: 1.0,
        incoming: 1.0,
    };
}

/// Where the morph starts and how many beats it spans.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MorphWindow {
    /// Song beat the window starts.
    pub start_beat: f64,
    /// Length in section beats: both sections play this many of their own beats in the window.
    pub length_beats: f64,
    /// Section beats per bar, used to place the shared-instrument hand-over on a bar line.
    pub bar_beats: f64,
}

impl MorphWindow {
    /// Linear progress (`0..=1`) at musical position `position` (section beats into the window).
    #[must_use]
    pub fn progress(&self, position: f64) -> f64 {
        (position / self.length_beats.max(BEAT_EPSILON)).clamp(0.0, 1.0)
    }

    /// Musical position where instruments shared by both sections switch from the outgoing to
    /// the incoming part: the bar line nearest the middle of the window (the exact middle for
    /// windows shorter than a bar).
    #[must_use]
    pub fn handoff_position(&self) -> f64 {
        let half = self.length_beats * 0.5;
        let bars_in_window = (self.length_beats / self.bar_beats).floor();
        if self.bar_beats <= 0.0 || bars_in_window < 1.0 {
            return half;
        }
        (half / self.bar_beats).round().clamp(1.0, bars_in_window) * self.bar_beats
    }

    fn contains(&self, position: f64) -> bool {
        position >= -BEAT_EPSILON && position < self.length_beats - BEAT_EPSILON
    }
}

/// Window, curve and tempi of one morph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MorphSpec {
    /// Beats the morph spans.
    pub window: MorphWindow,
    /// Progress shape of gains and tempo.
    pub curve: MorphCurve,
    /// Tempo of both sections.
    pub tempo: MorphTempo,
}

impl MorphSpec {
    /// Equal-power gains `(outgoing, incoming)` at musical position `position`.
    #[must_use]
    pub fn crossfade_gains(&self, position: f64) -> (f64, f64) {
        let shaped = self.curve.shape(self.window.progress(position));
        let angle = shaped * core::f64::consts::FRAC_PI_2;
        (angle.cos(), angle.sin())
    }
}

/// Why a morph could not be planned.
#[derive(Debug, Clone, PartialEq)]
pub enum MorphError {
    /// The target section does not exist.
    UnknownSection {
        /// Requested name.
        name: String,
        /// Sections that do exist, sorted.
        available: Vec<String>,
    },
    /// The morph length is not a positive number of beats.
    InvalidDuration(f64),
    /// A section tempo (time scale) is not positive.
    InvalidTempo(f64),
    /// A section has no recorded tempo.
    MissingTempo(String),
    /// No compiled song is loaded to morph within.
    NoGraphLoaded,
}

impl fmt::Display for MorphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSection { name, available } => {
                write!(f, "Section '{name}' not found (available: {available:?})")
            }
            Self::InvalidDuration(beats) => {
                write!(
                    f,
                    "Morph length must be a positive number of beats, got {beats}"
                )
            }
            Self::InvalidTempo(scale) => {
                write!(f, "Section tempo must be positive, got time scale {scale}")
            }
            Self::MissingTempo(name) => write!(f, "Section '{name}' has no recorded tempo"),
            Self::NoGraphLoaded => write!(f, "No compiled graph loaded in AudioRuntime"),
        }
    }
}

/// Which side of the morph an event belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Outgoing,
    Incoming,
}

/// Merges the outgoing and incoming sections' events into one morphed event list.
///
/// `outgoing` may contain events from before the window (they keep their exact beats, with notes
/// trimmed so nothing rings past its hand-over); outgoing events past the window are dropped.
/// `incoming` events before the window are dropped; events after it follow the glided window.
/// The result is sorted by time.
#[must_use]
pub fn morph_events(
    outgoing: Vec<ScheduledEvent>,
    incoming: Vec<ScheduledEvent>,
    plan: &MorphPlan,
) -> Vec<ScheduledEvent> {
    let shared = shared_instruments(&outgoing, &incoming, plan);
    let glides = ParameterGlides::plan(&outgoing, &incoming, plan);

    let mut merged = Vec::with_capacity(outgoing.len() + incoming.len() + glides.ramp_count());
    for (side, events) in [(Side::Outgoing, outgoing), (Side::Incoming, incoming)] {
        for event in events {
            let kept = if event.event_type == EVENT_AUTOMATE {
                glides.rewrite(side, event)
            } else if is_onset(&event) {
                let is_shared = shared.contains(event.target_id.as_str());
                morph_onset(side, event, plan, is_shared)
            } else {
                retime_other(side, event, plan)
            };
            merged.extend(kept);
        }
    }
    merged.extend(glides.into_ramp_events());
    merged.sort_by(|a, b| a.time_in_beats.total_cmp(&b.time_in_beats));
    merged
}

fn is_onset(event: &ScheduledEvent) -> bool {
    event.event_type == EVENT_NOTE_ON || event.event_type == EVENT_PLAY_CHORD
}

/// Instruments with notes inside the window on both sides.
fn shared_instruments(
    outgoing: &[ScheduledEvent],
    incoming: &[ScheduledEvent],
    plan: &MorphPlan,
) -> HashSet<String> {
    let window = plan.spec().window;
    let playing = |side: Side, events: &[ScheduledEvent]| -> HashSet<String> {
        events
            .iter()
            .filter(|ev| is_onset(ev) && window.contains(plan.position(side, ev.time_in_beats)))
            .map(|ev| ev.target_id.clone())
            .collect()
    };
    let outgoing_set = playing(Side::Outgoing, outgoing);
    playing(Side::Incoming, incoming)
        .into_iter()
        .filter(|target| outgoing_set.contains(target))
        .collect()
}

/// Applies the morph to one note onset; `None` drops it.
fn morph_onset(
    side: Side,
    mut event: ScheduledEvent,
    plan: &MorphPlan,
    is_shared: bool,
) -> Option<ScheduledEvent> {
    let spec = plan.spec();
    let window = spec.window;
    let position = plan.position(side, event.time_in_beats);
    let handoff = window.handoff_position();
    let release_by = match side {
        Side::Outgoing => {
            let release_by = if is_shared {
                handoff
            } else {
                window.length_beats
            };
            if position >= release_by - BEAT_EPSILON {
                return None;
            }
            if !is_shared && window.contains(position) {
                scale_velocity(&mut event, spec.crossfade_gains(position).0)?;
            }
            Some(release_by)
        }
        Side::Incoming => {
            if position < -BEAT_EPSILON {
                return None;
            }
            if window.contains(position) {
                if is_shared {
                    if position < handoff - BEAT_EPSILON {
                        return None;
                    }
                } else {
                    scale_velocity(&mut event, spec.crossfade_gains(position).1)?;
                }
            }
            None
        }
    };
    retime_note(side, &mut event, plan, release_by);
    Some(event)
}

/// Scales the note velocity by `gain`; `None` when the note would be inaudible.
fn scale_velocity(event: &mut ScheduledEvent, gain: f64) -> Option<()> {
    if gain < MIN_AUDIBLE_FADE_GAIN {
        return None;
    }
    let velocity = event
        .params
        .get(PARAM_VELOCITY)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(DEFAULT_NOTE_VELOCITY);
    event
        .params
        .insert(PARAM_VELOCITY.into(), serde_json::json!(velocity * gain));
    Some(())
}

/// Moves a note onto the morph's tempo map, releasing it no later than musical position
/// `release_by`. Notes that end before the window are left untouched.
fn retime_note(side: Side, event: &mut ScheduledEvent, plan: &MorphPlan, release_by: Option<f64>) {
    let onset = event.time_in_beats;
    let warped_onset = plan.warp(side, onset);
    if let Some(duration) = event
        .params
        .get(PARAM_DURATION_BEATS)
        .and_then(serde_json::Value::as_f64)
    {
        let mut release = onset + duration;
        if let Some(limit) = release_by {
            release = release.min(plan.original_beat(side, limit));
        }
        if release > plan.start_beat() {
            let warped_duration = (plan.warp(side, release) - warped_onset).max(0.0);
            event.params.insert(
                PARAM_DURATION_BEATS.into(),
                serde_json::json!(warped_duration),
            );
        }
    }
    event.time_in_beats = warped_onset;
}

/// Note-offs, glides and other non-onset events: outgoing ones stop at the window end,
/// incoming ones start at the window start; both follow the tempo map.
fn retime_other(side: Side, mut event: ScheduledEvent, plan: &MorphPlan) -> Option<ScheduledEvent> {
    let position = plan.position(side, event.time_in_beats);
    let keep = match side {
        Side::Outgoing => position <= plan.spec().window.length_beats + BEAT_EPSILON,
        Side::Incoming => position >= -BEAT_EPSILON,
    };
    keep.then(|| {
        event.time_in_beats = plan.warp(side, event.time_in_beats);
        event
    })
}

#[cfg(test)]
mod tests;
