//! Parameter automation during a morph: one glide per parameter that both sections automate,
//! and every other ramp moved onto the morph's tempo map.

use alloc::{string::String, vec::Vec};

use hashbrown::{HashMap, HashSet};

use super::{BEAT_EPSILON, MorphPlan, Side, retime_other};
use crate::{
    automation_shape::AutomationSegment,
    types::{
        ScheduledEvent,
        constants::{PARAM_END_BEAT, PARAM_START_BEAT},
    },
};

/// `(target, parameter)` key of an automated parameter.
type ParameterKey = (String, String);

/// Parameter glides planned for one morph.
pub(super) struct ParameterGlides<'a> {
    plan: &'a MorphPlan,
    /// Parameters automated by both sections, which the morph takes over inside the window.
    glided: HashSet<ParameterKey>,
    /// Replacement ramps: one glide per parameter plus trimmed incoming continuations.
    ramps: Vec<AutomationSegment>,
}

impl<'a> ParameterGlides<'a> {
    pub(super) fn plan(
        outgoing: &[ScheduledEvent],
        incoming: &[ScheduledEvent],
        plan: &'a MorphPlan,
    ) -> Self {
        let window_start = plan.start_beat();
        let incoming_end = plan.incoming_window_end();
        let outgoing_segments = segments_by_key(outgoing);
        let incoming_segments = segments_by_key(incoming);
        let mut glided = HashSet::new();
        let mut ramps = Vec::new();
        for (key, in_segments) in &incoming_segments {
            let Some(out_segments) = outgoing_segments.get(key) else {
                continue;
            };
            let Some(from) = value_at(out_segments, window_start) else {
                continue;
            };
            let Some(to) = value_at(in_segments, incoming_end) else {
                continue;
            };
            glided.insert(key.clone());
            ramps.push(AutomationSegment {
                target_id: key.0.clone(),
                parameter: key.1.clone(),
                from,
                to,
                start_beat: window_start,
                end_beat: plan.end_beat(),
                shape: plan.spec().curve.automation_shape(&key.1),
            });
            ramps.extend(
                in_segments
                    .iter()
                    .filter_map(|segment| continuation_after(segment, incoming_end, plan)),
            );
        }
        Self {
            plan,
            glided,
            ramps,
        }
    }

    pub(super) const fn ramp_count(&self) -> usize {
        self.ramps.len()
    }

    pub(super) fn into_ramp_events(self) -> impl Iterator<Item = ScheduledEvent> {
        self.ramps.into_iter().map(|segment| segment.to_event())
    }

    /// Keeps, drops or retimes an automation event of one side.
    pub(super) fn rewrite(&self, side: Side, event: ScheduledEvent) -> Option<ScheduledEvent> {
        let Some(segment) = AutomationSegment::from_event(&event) else {
            return retime_other(side, event, self.plan);
        };
        let window_start = self.plan.start_beat();
        let starts_before_window = segment.start_beat < window_start - BEAT_EPSILON;
        let key = (segment.target_id.clone(), segment.parameter.clone());
        if self.glided.contains(&key) {
            return match side {
                // The glide starts at the window start and supersedes anything already running.
                Side::Outgoing => starts_before_window.then_some(event),
                // Incoming ramps inside the window are replaced by the glide and continuation.
                Side::Incoming => (segment.start_beat
                    >= self.plan.incoming_window_end() - BEAT_EPSILON)
                    .then(|| self.retimed(side, event, &segment)),
            };
        }
        let position = self.plan.position(side, segment.start_beat);
        match side {
            Side::Outgoing if starts_before_window => Some(event),
            Side::Outgoing => (position <= self.plan.spec().window.length_beats + BEAT_EPSILON)
                .then(|| self.retimed(side, event, &segment)),
            Side::Incoming => {
                (position >= -BEAT_EPSILON).then(|| self.retimed(side, event, &segment))
            }
        }
    }

    /// Moves a ramp's start and end onto the tempo map, keeping its other parameters.
    fn retimed(
        &self,
        side: Side,
        mut event: ScheduledEvent,
        segment: &AutomationSegment,
    ) -> ScheduledEvent {
        let start = self.plan.warp(side, segment.start_beat);
        let end = self.plan.warp(side, segment.end_beat);
        event.time_in_beats = start;
        event
            .params
            .insert(PARAM_START_BEAT.into(), serde_json::json!(start));
        event
            .params
            .insert(PARAM_END_BEAT.into(), serde_json::json!(end));
        event
    }
}

fn segments_by_key(events: &[ScheduledEvent]) -> HashMap<ParameterKey, Vec<AutomationSegment>> {
    let mut by_key: HashMap<ParameterKey, Vec<AutomationSegment>> = HashMap::new();
    for segment in events.iter().filter_map(AutomationSegment::from_event) {
        by_key
            .entry((segment.target_id.clone(), segment.parameter.clone()))
            .or_default()
            .push(segment);
    }
    by_key
}

/// Value of a parameter at `beat` given its segments in declaration order: the latest segment
/// starting at or before `beat` wins (ties go to the one declared last).
fn value_at(segments: &[AutomationSegment], beat: f64) -> Option<f32> {
    segments
        .iter()
        .enumerate()
        .filter(|(_, segment)| segment.start_beat <= beat + BEAT_EPSILON)
        .max_by(|(ia, a), (ib, b)| a.start_beat.total_cmp(&b.start_beat).then(ia.cmp(ib)))
        .map(|(_, segment)| segment.value_at_beat(beat))
}

/// Remainder of an incoming ramp that is still running when the incoming side's window part
/// originally ended, restarted at the end of the glided window.
fn continuation_after(
    segment: &AutomationSegment,
    incoming_end: f64,
    plan: &MorphPlan,
) -> Option<AutomationSegment> {
    let starts_inside = segment.start_beat < incoming_end - BEAT_EPSILON;
    let ends_after = segment.end_beat > incoming_end + BEAT_EPSILON;
    (starts_inside && ends_after).then(|| AutomationSegment {
        from: segment.value_at_beat(incoming_end),
        start_beat: plan.end_beat(),
        end_beat: plan.warp_incoming(segment.end_beat),
        ..segment.clone()
    })
}
