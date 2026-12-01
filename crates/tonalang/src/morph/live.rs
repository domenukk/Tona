//! Live section morphs: splices a morph into a running song's timeline so playback glides from
//! wherever the playhead is into another section, then carries on from that section.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use super::{
    BEAT_EPSILON, MorphCurve, MorphError, MorphPlan, MorphSpec, MorphTempo, MorphWindow,
    morph_events,
};
use crate::types::{
    CompiledGraph, ScheduledEvent,
    constants::{PARAM_DURATION_BEATS, PARAM_END_BEAT, PARAM_START_BEAT},
};

/// Section map of a compiled graph: name → `(start_beat, duration_beats)`.
pub type SectionMap = HashMap<String, (f64, f64)>;
/// Time scale of song beats outside every section.
const SONG_TIME_SCALE: f64 = 1.0;

/// A live request to morph into `target_section`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiveMorphRequest<'a> {
    /// Section to morph into (`"drop"`, `"#drop"`).
    pub target_section: &'a str,
    /// Song beat where the morph starts (already quantized by the caller).
    pub start_beat: f64,
    /// Requested morph length in section beats; capped at the target section's length.
    pub length_beats: f64,
    /// Progress shape of gains and tempo.
    pub curve: MorphCurve,
    /// Section beats per bar for the shared-instrument hand-over.
    pub bar_beats: f64,
}

/// The song timeline after splicing a live morph.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveMorphTimeline {
    /// Raw (unexpanded) events: history before the morph, the morph window, then the target
    /// section and everything after it, following the playhead.
    pub events: Vec<ScheduledEvent>,
    /// Section map in the new timeline (sections begun before the morph plus the moved target
    /// onwards).
    pub sections: SectionMap,
    /// Length of the new timeline in beats.
    pub loop_length_beats: f64,
    /// When the morph plays.
    pub span: MorphSpan,
}

/// Song beats a planned morph occupies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MorphSpan {
    /// Song beat the morph starts.
    pub start_beat: f64,
    /// Song beat the morph ends and the target section plays on its own.
    pub end_beat: f64,
}

/// The bar grid of whatever plays at a song beat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocalGrid {
    /// Song beat the grid starts (the playing section's start, or `0` outside sections).
    pub origin_beat: f64,
    /// Section beats per song beat.
    pub time_scale: f64,
}

impl LocalGrid {
    /// First song beat at or after `beat` that lies on the grid of `quantize_beats` section
    /// beats (`beat` itself when `quantize_beats` is not positive).
    #[must_use]
    pub fn next_boundary(&self, beat: f64, quantize_beats: f64) -> f64 {
        if quantize_beats <= 0.0 {
            return beat;
        }
        let local = (beat - self.origin_beat) * self.time_scale;
        let boundary = (local / quantize_beats - BEAT_EPSILON).ceil() * quantize_beats;
        (self.origin_beat + boundary / self.time_scale).max(beat)
    }
}

/// Normalises a section reference (`#drop`, `:drop`, `"drop"`) to its bare name.
#[must_use]
pub fn clean_section_name(name: &str) -> &str {
    name.trim()
        .trim_start_matches('#')
        .trim_start_matches(':')
        .trim_matches('"')
}

/// Bar grid at song beat `beat`: the latest-starting section that contains it, or the song grid.
///
/// # Errors
///
/// Returns [`MorphError::MissingTempo`] / [`MorphError::InvalidTempo`] for a malformed graph.
pub fn local_grid_at(graph: &CompiledGraph, beat: f64) -> Result<LocalGrid, MorphError> {
    let playing = graph
        .sections
        .iter()
        .filter(|(_, (start, dur))| {
            *start <= beat + BEAT_EPSILON && beat < start + dur - BEAT_EPSILON
        })
        .max_by(|(_, (a, _)), (_, (b, _))| a.total_cmp(b));
    let Some((name, &(origin_beat, _))) = playing else {
        return Ok(LocalGrid {
            origin_beat: 0.0,
            time_scale: SONG_TIME_SCALE,
        });
    };
    Ok(LocalGrid {
        origin_beat,
        time_scale: section_time_scale(graph, name)?,
    })
}

fn section_time_scale(graph: &CompiledGraph, name: &str) -> Result<f64, MorphError> {
    let scale = *graph
        .section_time_scales
        .get(name)
        .ok_or_else(|| MorphError::MissingTempo(name.to_string()))?;
    if scale > 0.0 {
        Ok(scale)
    } else {
        Err(MorphError::InvalidTempo(scale))
    }
}

/// Plans a live morph from the playhead into `request.target_section`.
///
/// # Errors
///
/// Returns [`MorphError`] when the section is unknown, the length is not positive or a tempo is
/// missing.
pub fn splice_live_morph(
    graph: &CompiledGraph,
    request: &LiveMorphRequest<'_>,
) -> Result<LiveMorphTimeline, MorphError> {
    let name = clean_section_name(request.target_section);
    let (target_name, &(target_start, target_dur)) = graph
        .sections
        .iter()
        .find(|(section, _)| section.eq_ignore_ascii_case(name))
        .ok_or_else(|| {
            let mut available: Vec<String> = graph.sections.keys().cloned().collect();
            available.sort_unstable();
            MorphError::UnknownSection {
                name: name.to_string(),
                available,
            }
        })?;
    let incoming_scale = section_time_scale(graph, target_name)?;
    let outgoing_scale = local_grid_at(graph, request.start_beat)?.time_scale;
    let plan = MorphPlan::new(MorphSpec {
        window: MorphWindow {
            start_beat: request.start_beat,
            length_beats: request.length_beats.min(target_dur * incoming_scale),
            bar_beats: request.bar_beats,
        },
        curve: request.curve,
        tempo: MorphTempo {
            outgoing: outgoing_scale,
            incoming: incoming_scale,
        },
    })
    .map_err(|error| match error {
        MorphError::InvalidDuration(_) => MorphError::InvalidDuration(request.length_beats),
        other => other,
    })?;

    let outgoing_end = plan.outgoing_window_end();
    let shift = request.start_beat - target_start;
    let outgoing: Vec<ScheduledEvent> = graph
        .events
        .iter()
        .filter(|ev| ev.time_in_beats < outgoing_end - BEAT_EPSILON)
        .cloned()
        .collect();
    let incoming: Vec<ScheduledEvent> = graph
        .events
        .iter()
        .filter(|ev| ev.time_in_beats >= target_start - BEAT_EPSILON)
        .map(|ev| shifted(ev, shift))
        .collect();
    let events = morph_events(outgoing, incoming, &plan);
    let sections = spliced_sections(&graph.sections, &plan, target_start, shift);
    let loop_length_beats = timeline_length(&events, &sections);
    Ok(LiveMorphTimeline {
        events,
        sections,
        loop_length_beats,
        span: MorphSpan {
            start_beat: plan.start_beat(),
            end_beat: plan.end_beat(),
        },
    })
}

/// Copy of `event` moved by `shift` beats, including its beat-valued parameters.
fn shifted(event: &ScheduledEvent, shift: f64) -> ScheduledEvent {
    let mut moved = event.clone();
    moved.time_in_beats += shift;
    for key in [PARAM_START_BEAT, PARAM_END_BEAT] {
        if let Some(beat) = moved.params.get(key).and_then(serde_json::Value::as_f64) {
            moved
                .params
                .insert(key.to_string(), serde_json::json!(beat + shift));
        }
    }
    moved
}

/// Sections that ended before the morph keep their place and the one being left ends with the
/// morph; the target section and every section after it move onto the morph's tempo map behind
/// the playhead. Sections between the playhead and the target are skipped.
fn spliced_sections(
    sections: &SectionMap,
    plan: &MorphPlan,
    target_start: f64,
    shift: f64,
) -> SectionMap {
    let morph_start = plan.start_beat();
    let mut spliced: SectionMap = sections
        .iter()
        .filter(|(_, (start, _))| *start < morph_start - BEAT_EPSILON)
        .map(|(name, &(start, dur))| {
            let ends_inside_history = start + dur <= morph_start + BEAT_EPSILON;
            let span = if ends_inside_history {
                (start, dur)
            } else {
                (start, plan.end_beat() - start)
            };
            (name.clone(), span)
        })
        .collect();
    for (name, &(start, dur)) in sections {
        if start >= target_start - BEAT_EPSILON {
            let moved_start = plan.warp_incoming(start + shift);
            let moved_end = plan.warp_incoming(start + shift + dur);
            spliced.insert(name.clone(), (moved_start, moved_end - moved_start));
        }
    }
    spliced
}

/// Beat at which the last section or note of the timeline ends.
fn timeline_length(events: &[ScheduledEvent], sections: &SectionMap) -> f64 {
    let section_end = sections
        .values()
        .map(|(start, dur)| start + dur)
        .fold(0.0, f64::max);
    let event_end = events
        .iter()
        .map(|ev| {
            let duration = ev
                .params
                .get(PARAM_DURATION_BEATS)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0);
            ev.time_in_beats + duration
        })
        .fold(0.0, f64::max);
    section_end.max(event_end)
}
