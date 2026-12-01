//! Common data structures for audio runtime.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use serde::{Deserialize, Serialize};

use crate::{
    automation_shape::{AutomationSegment, AutomationShape, span_progress},
    types::{
        ScheduledEvent,
        constants::{EVENT_NOTE_OFF, EVENT_NOTE_ON, PARAM_DURATION_BEATS},
    },
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SampleBuffer {
    pub data: Vec<f32>,
    pub sample_rate: f32,
    pub channels: usize,
    /// Optional explicit slice boundaries `(start_frame, end_frame)` (or normalized `0.0..=1.0`),
    /// such as variable-length syllable boundaries produced by [`audio_engine::dsp::vocal_synth`].
    #[serde(default)]
    pub slices: Vec<(f32, f32)>,
}

impl SampleBuffer {
    /// Total audio frames (`data.len() / channels.max(1)`).
    #[must_use]
    pub fn frames(&self) -> usize {
        self.data.len() / self.channels.max(1)
    }
}

/// Loaded sample reference and duration in seconds recorded per [`audio_engine::graph::NodeId`].
#[derive(Debug, Clone)]
pub(crate) struct SamplerClipMeta {
    pub sample_ref: alloc::sync::Arc<str>,
    pub duration_secs: f64,
}

/// Lock-free per-sampler active clip metadata table pre-populated off the RT thread.
///
/// Updating an existing sampler node's active clip swaps a pre-allocated `Arc<str>` in place with
/// zero mutex locks and zero RT heap allocations.
#[derive(Debug, Default)]
pub(crate) struct SamplerClipMetaMap {
    entries: Vec<(audio_engine::graph::NodeId, SamplerClipMeta)>,
}

impl SamplerClipMetaMap {
    pub(crate) fn insert(&mut self, node_id: audio_engine::graph::NodeId, meta: SamplerClipMeta) {
        if let Some((_, slot)) = self.entries.iter_mut().find(|(id, _)| *id == node_id) {
            *slot = meta;
        } else {
            self.entries.push((node_id, meta));
        }
    }

    pub(crate) fn set_in_place(
        &mut self,
        node_id: audio_engine::graph::NodeId,
        sample_ref: alloc::sync::Arc<str>,
        duration_secs: f64,
    ) {
        if let Some((_, slot)) = self.entries.iter_mut().find(|(id, _)| *id == node_id) {
            slot.sample_ref = sample_ref;
            slot.duration_secs = duration_secs;
            return;
        }
        #[cfg(feature = "std")]
        if audio_engine::safety::is_in_real_time_context() {
            return;
        }
        self.entries.push((
            node_id,
            SamplerClipMeta {
                sample_ref,
                duration_secs,
            },
        ));
    }

    #[must_use]
    pub(crate) fn get(&self, node_id: audio_engine::graph::NodeId) -> Option<&SamplerClipMeta> {
        self.entries
            .iter()
            .find(|(id, _)| *id == node_id)
            .map(|(_, meta)| meta)
    }

    pub(crate) fn remove(&mut self, node_id: audio_engine::graph::NodeId) {
        self.entries.retain(|(id, _)| *id != node_id);
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }
}

#[derive(Debug, Clone)]
pub struct AutomationCurve {
    pub target_id: String,
    pub parameter: String,
    pub from: f32,
    pub to: f32,
    pub start_beat: f64,
    pub end_beat: f64,
    pub shape: AutomationShape,
    /// Optional beat offset `start_beat - orig_start_beat` when split on the left (`right_ev`).
    pub orig_pre_beats: Option<f64>,
    /// Optional pre-split start value paired with [`Self::orig_pre_beats`].
    pub orig_from: Option<f32>,
    /// Optional pre-truncation full span duration (`orig_end_beat - eff_start_beat`);
    /// translation-invariant under loop-tiling beat shifts.
    pub orig_span_beats: Option<f64>,
    /// Optional pre-truncation endpoint value paired with [`Self::orig_span_beats`].
    pub orig_to: Option<f32>,
    /// True when the automation event carries `"unit": "db"` and interpolates in dB before
    /// converting to linear amplitude via [`crate::automation_shape::db_ramp_value_to_linear`].
    pub is_db: bool,
    /// True when the scheduled automation event explicitly requested log-Hz / per-octave scaling.
    pub is_log_hz: bool,
    /// Beat at which a later automation (ramp or `=` snap) on the same target parameter takes
    /// over; this curve stops driving the parameter from then on. `f64::INFINITY` when nothing
    /// supersedes it.
    pub superseded_at_beat: f64,
}

impl AutomationCurve {
    /// True when this curve was truncated or lane-split from a wider original ramp span.
    #[must_use]
    pub fn has_orig_coords(&self) -> bool {
        const ORIG_SPAN_EPS: f64 = 1.0e-9;
        let pre = self.orig_pre_beats.unwrap_or(0.0).max(0.0);
        let active_span = (self.end_beat - self.start_beat).max(0.0);
        let full_span = self.orig_span_beats.unwrap_or(pre + active_span);
        pre > ORIG_SPAN_EPS || full_span > active_span + ORIG_SPAN_EPS
    }

    /// Resolves `(effective_from, effective_to, progress)` at `beat` (clamped to
    /// `[start_beat ..= end_beat]`), evaluating along the original full curve coordinates when
    /// truncated or split.
    #[must_use]
    pub fn effective_bounds_and_progress(&self, beat: f64) -> (f32, f32, f32) {
        let clamped_beat = beat.clamp(self.start_beat, self.end_beat);
        if self.has_orig_coords() {
            let eff_start = self.start_beat - self.orig_pre_beats.unwrap_or(0.0).max(0.0);
            let eff_end = self
                .orig_span_beats
                .map_or(self.end_beat, |span| eff_start + span);
            let eff_from = self.orig_from.unwrap_or(self.from);
            let eff_to = self.orig_to.unwrap_or(self.to);
            (
                eff_from,
                eff_to,
                span_progress(eff_start, eff_end, clamped_beat),
            )
        } else {
            (
                self.from,
                self.to,
                span_progress(self.start_beat, self.end_beat, clamped_beat),
            )
        }
    }

    /// Resolves `(progress, effective_to)` at `beat` (clamped to `[start_beat ..= end_beat]`).
    #[must_use]
    pub fn effective_progress_and_to(&self, beat: f64) -> (f32, f32) {
        let (_, eff_to, progress) = self.effective_bounds_and_progress(beat);
        (progress, eff_to)
    }

    /// Parameter value this curve produces at `beat` (clamped to its span; returns dB when `is_db`).
    #[must_use]
    pub fn value_at_beat(&self, beat: f64) -> f32 {
        let (eff_from, eff_to, progress) = self.effective_bounds_and_progress(beat);
        if self.is_db {
            self.shape.db_value_at(eff_from, eff_to, progress)
        } else {
            self.shape.value_at_with_log_hz(
                eff_from,
                eff_to,
                progress,
                &self.parameter,
                self.is_log_hz,
            )
        }
    }

    /// True while this curve owns its parameter at `beat`: inside its span and not yet
    /// superseded by a later automation on the same parameter.
    #[must_use]
    pub fn drives_at(&self, beat: f64) -> bool {
        const BEAT_BOUNDARY_EPSILON: f64 = 1.0e-9;
        beat + BEAT_BOUNDARY_EPSILON >= self.start_beat
            && beat <= self.end_beat + BEAT_BOUNDARY_EPSILON
            && beat + BEAT_BOUNDARY_EPSILON < self.superseded_at_beat
    }
}

/// Expands raw scheduled events by generating matching `NoteOff/chord_off` events
/// for every `NoteOn/play_chord/chords` event that has a duration.
///
/// This is the single source of truth for note-off expansion, used by both
/// `load_graph` and `hot_reload_quantized`.
pub fn expand_note_events(events: &[ScheduledEvent]) -> Vec<ScheduledEvent> {
    let mut expanded = Vec::new();
    for ev in events {
        expanded.push(ev.clone());
        if ev.event_type == EVENT_NOTE_ON {
            let dur = ev
                .params
                .get(PARAM_DURATION_BEATS)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.5);
            if dur > 0.0 {
                let mut off_params = ev.params.clone();
                off_params.remove(PARAM_DURATION_BEATS);
                expanded.push(ScheduledEvent {
                    time_in_beats: ev.time_in_beats + dur,
                    target_id: ev.target_id.clone(),
                    event_type: EVENT_NOTE_OFF.to_string(),
                    params: off_params,
                    source_spans: alloc::vec::Vec::new(),
                });
            }
        } else if ev.event_type == "play_chord" || ev.event_type == "chords" {
            let dur = ev
                .params
                .get(PARAM_DURATION_BEATS)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(1.0);
            if dur > 0.0 {
                let mut off_params = ev.params.clone();
                off_params.remove(PARAM_DURATION_BEATS);
                expanded.push(ScheduledEvent {
                    time_in_beats: ev.time_in_beats + dur,
                    target_id: ev.target_id.clone(),
                    event_type: "chord_off".to_string(),
                    params: off_params,
                    source_spans: alloc::vec::Vec::new(),
                });
            }
        }
    }
    expanded
}

/// Parses a scheduled automation event into an `AutomationCurve` if the event type is `EVENT_AUTOMATE`.
///
/// Shared between `load_graph` and `hot_reload_quantized` to avoid code duplication.
/// Returns `None` if the event type is not an automation event.
#[must_use]
pub fn parse_automation_event(ev: &ScheduledEvent) -> Option<AutomationCurve> {
    let segment = AutomationSegment::from_event(ev)?;
    let meta = crate::automation_shape::extract_ramp_origin_metadata(ev, segment.start_beat);
    let is_db = ev.params.get("unit").and_then(serde_json::Value::as_str) == Some("db");
    let is_log_hz = segment.is_log_hz();
    Some(AutomationCurve {
        target_id: segment.target_id,
        parameter: segment.parameter,
        from: segment.from,
        to: segment.to,
        start_beat: segment.start_beat,
        end_beat: segment.end_beat,
        shape: segment.shape,
        orig_pre_beats: meta.orig_pre_beats,
        orig_from: meta.orig_from,
        orig_span_beats: meta.orig_span_beats,
        orig_to: meta.orig_to,
        is_db,
        is_log_hz,
        superseded_at_beat: f64::INFINITY,
    })
}

#[must_use]
fn strip_auto_filter_suffix(id: &str) -> &str {
    let suffix = crate::evaluator::AUTO_FILTER_SUFFIX;
    if id.len() > suffix.len() {
        let split_at = id.len() - suffix.len();
        if id
            .get(split_at..)
            .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
            && let Some(stem) = id.get(..split_at)
        {
            return stem;
        }
    }
    id
}

#[must_use]
fn same_companion_filter_stem(a: &str, b: &str) -> bool {
    strip_auto_filter_suffix(a).eq_ignore_ascii_case(strip_auto_filter_suffix(b))
}

/// Marks, for every automation, the start beat of the next automation on the same `(target_id, parameter)`.
///
/// Ensures a later ramp or snap always wins over an earlier curve that is
/// still (or at its last point) active — e.g. a section-start `hp.cutoff = 20.hz` right where the
/// previous section's `20.hz -> 520.hz` ramp ends. Among automations starting on the same beat,
/// the one declared last wins.
pub fn mark_superseded_automations(automations: &mut [AutomationCurve]) {
    for index in 0..automations.len() {
        let (target_id, parameter, start_beat) = {
            let auto = &automations[index];
            (
                auto.target_id.clone(),
                auto.parameter.clone(),
                auto.start_beat,
            )
        };
        let canon_param =
            crate::evaluator::expressions::song_param_query::canonical_param_name(&parameter);
        let is_companion_filter_param =
            matches!(canon_param.as_ref(), "cutoff" | "resonance" | "drive");
        let superseded_at = automations
            .iter()
            .enumerate()
            .filter(|(other_index, other)| {
                let same_param =
                    crate::evaluator::expressions::song_param_query::canonical_param_name(
                        &other.parameter,
                    )
                    .eq_ignore_ascii_case(&canon_param);
                let same_target = other.target_id.eq_ignore_ascii_case(&target_id)
                    || (is_companion_filter_param
                        && same_companion_filter_stem(&other.target_id, &target_id));
                *other_index != index
                    && same_target
                    && same_param
                    && (other.start_beat > start_beat
                        || (other.start_beat == start_beat && *other_index > index))
            })
            .map(|(_, other)| other.start_beat)
            .fold(f64::INFINITY, f64::min);
        automations[index].superseded_at_beat = superseded_at;
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::ToString;

    use super::*;

    fn curve(start_beat: f64, end_beat: f64) -> AutomationCurve {
        AutomationCurve {
            target_id: "hp".to_string(),
            parameter: "cutoff".to_string(),
            from: 20.0,
            to: 520.0,
            start_beat,
            end_beat,
            shape: AutomationShape::Linear,
            orig_pre_beats: None,
            orig_from: None,
            orig_span_beats: None,
            orig_to: None,
            is_db: false,
            is_log_hz: true,
            superseded_at_beat: f64::INFINITY,
        }
    }

    #[test]
    fn snap_at_ramp_end_supersedes_the_ramp() {
        const RAMP_START: f64 = 4.0;
        const RAMP_END: f64 = 8.0;
        let mut automations = [curve(RAMP_START, RAMP_END), curve(RAMP_END, RAMP_END)];
        mark_superseded_automations(&mut automations);
        assert!(automations[0].drives_at(RAMP_END - 0.5));
        assert!(
            !automations[0].drives_at(RAMP_END),
            "the snap owns its beat"
        );
        assert!(automations[1].drives_at(RAMP_END));
        assert!(automations[1].superseded_at_beat.is_infinite());
    }

    #[test]
    fn other_parameters_do_not_supersede() {
        let mut automations = [curve(0.0, 8.0), curve(4.0, 4.0)];
        automations[1].parameter = "resonance".to_string();
        mark_superseded_automations(&mut automations);
        assert!(automations[0].drives_at(6.0));
    }

    #[test]
    fn same_start_last_declared_wins() {
        let mut automations = [curve(2.0, 4.0), curve(2.0, 6.0)];
        mark_superseded_automations(&mut automations);
        assert!(!automations[0].drives_at(3.0));
        assert!(automations[1].drives_at(3.0));
    }

    #[test]
    fn subsample_float_drift_at_ramp_end_still_yields_to_snap() {
        const RAMP_START: f64 = 4.0;
        const RAMP_END: f64 = 8.0;
        const SUBSAMPLE_DRIFT: f64 = 5.0e-13;
        let mut automations = [curve(RAMP_START, RAMP_END), curve(RAMP_END, RAMP_END)];
        mark_superseded_automations(&mut automations);
        assert!(!automations[0].drives_at(RAMP_END - SUBSAMPLE_DRIFT));
        assert!(automations[1].drives_at(RAMP_END - SUBSAMPLE_DRIFT));
    }
}
