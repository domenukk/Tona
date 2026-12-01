//! Clip overlay, lane pre-hold emission, macro lane expansion, and section/lane overlap
//! splitting for `song { }` arrangement blocks (`SPEC.md` §13.2 & §13.4).

extern crate alloc;

use alloc::{format, string::ToString, vec::Vec};

use super::{
    song_evaluation::TrackClip,
    song_param_query::{automation_value_to_f64, canonical_param_name, map_curve_tag},
};
use crate::{
    ast::{MacroDef, MacroTarget, SongAutomationLaneRow, SongAutomationPoint, SongAutomationValue},
    automation_shape::{AutomationSegment, span_progress},
    evaluator::{
        Environment, Evaluator,
        events_scheduling::{self, AutomationCurve},
        methods::automation::ParamUnit,
        statements::macros::{MacroTargetExprBounds, eval_macro_knob_value},
    },
    types::{ScheduledEvent, SourceLocation, constants::CURVE_STEP},
};

const BEAT_OVERLAP_EPS: f64 = 1.0e-6;
const CLIP_OFFSET_MATCH_EPS: f64 = 1.0e-4;
const KEY_PARAMETER: &str = "parameter";
const KEY_START_BEAT: &str = "start_beat";
const KEY_END_BEAT: &str = "end_beat";
const KEY_FROM: &str = "from";
const KEY_TO: &str = "to";
const KEY_SOURCE: &str = "source";
const KEY_UNIT: &str = "unit";
const SOURCE_LANE: &str = "lane";
const SOURCE_LANE_PRE_HOLD: &str = "lane_pre_hold";
const UNIT_DB: &str = "db";
const UNIT_HZ: &str = "hz";

/// A clip span that [`apply_clip_overlay`] can keep, trim, split or replace (`SPEC.md` §13.2).
///
/// Implemented by the evaluator's scheduled clips and by the studio's derived timeline clips, so
/// both resolve `song { }` row precedence with the same rules.
pub trait OverlayClip: Clone {
    fn start_beat(&self) -> f64;
    fn end_beat(&self) -> f64;
    /// Content offset (`from:`) in beats at the clip start.
    fn content_offset(&self) -> f64;
    fn is_named(&self) -> bool;
    fn is_rest(&self) -> bool;
    fn set_end_beat(&mut self, end_beat: f64);
    /// Moves the start to `start_beat`, advancing the content offset by the trimmed amount.
    fn trim_front_to(&mut self, start_beat: f64);
    /// Returns `true` when partial boundary overlaps with another audio clip must preserve both
    /// full spans for simultaneous dual-voice equal-power crossfading (`M40.2`).
    fn supports_dual_voice_crossfade(&self) -> bool {
        false
    }
}

impl OverlayClip for TrackClip {
    fn start_beat(&self) -> f64 {
        self.start_beat
    }

    fn end_beat(&self) -> f64 {
        self.end_beat
    }

    fn content_offset(&self) -> f64 {
        self.from_offset
    }

    fn is_named(&self) -> bool {
        self.name.is_some()
    }

    fn is_rest(&self) -> bool {
        self.is_rest
    }

    fn set_end_beat(&mut self, end_beat: f64) {
        self.end_beat = end_beat;
    }

    fn trim_front_to(&mut self, start_beat: f64) {
        self.from_offset += start_beat - self.start_beat;
        self.start_beat = start_beat;
    }

    fn supports_dual_voice_crossfade(&self) -> bool {
        !self.is_rest
            && !self.is_muted
            && matches!(self.content, crate::ast::SongClipContent::AudioFile(_))
    }
}

/// Applies a new track or rest row clip over existing clips on that track (`SPEC.md` §13.2).
pub fn apply_clip_overlay<C: OverlayClip>(clips: &mut Vec<C>, new_clip: C) {
    let (s, e) = (new_clip.start_beat(), new_clip.end_beat());
    let mut updated = Vec::new();
    for c in clips.drain(..) {
        let is_partial_audio_xfade = c.supports_dual_voice_crossfade()
            && new_clip.supports_dual_voice_crossfade()
            && ((s > c.start_beat() + BEAT_OVERLAP_EPS
                && s < c.end_beat() - BEAT_OVERLAP_EPS
                && e > c.end_beat() + BEAT_OVERLAP_EPS)
                || (s < c.start_beat() - BEAT_OVERLAP_EPS
                    && e > c.start_beat() + BEAT_OVERLAP_EPS
                    && e < c.end_beat() - BEAT_OVERLAP_EPS));
        if c.end_beat() <= s + BEAT_OVERLAP_EPS
            || c.start_beat() >= e - BEAT_OVERLAP_EPS
            || is_partial_audio_xfade
        {
            updated.push(c);
        } else if (!new_clip.is_rest() && (c.start_beat() - s).abs() < BEAT_OVERLAP_EPS)
            || (s < c.start_beat() + BEAT_OVERLAP_EPS && e > c.end_beat() - BEAT_OVERLAP_EPS)
            || (!c.is_named()
                && new_clip.is_named()
                && (s - new_clip.content_offset() - c.start_beat()).abs() < CLIP_OFFSET_MATCH_EPS)
        {
        } else if s > c.start_beat() + BEAT_OVERLAP_EPS && e < c.end_beat() - BEAT_OVERLAP_EPS {
            let mut left = c.clone();
            left.set_end_beat(s);
            let mut right = c;
            right.trim_front_to(e);
            updated.push(left);
            updated.push(right);
        } else if s > c.start_beat() + BEAT_OVERLAP_EPS {
            let mut left = c;
            left.set_end_beat(s);
            updated.push(left);
        } else {
            let mut right = c;
            right.trim_front_to(e);
            updated.push(right);
        }
    }
    if !new_clip.is_rest() {
        updated.push(new_clip);
    }
    updated.sort_by(|a, b| a.start_beat().total_cmp(&b.start_beat()));
    *clips = updated;
}

#[must_use]
fn resolve_full_segment_coords(
    seg: &AutomationSegment,
    ev: &ScheduledEvent,
) -> (f64, f32, f64, f32) {
    let meta = crate::automation_shape::extract_ramp_origin_metadata(ev, seg.start_beat);
    let eff_start = seg.start_beat - meta.orig_pre_beats.unwrap_or(0.0);
    let eff_from = meta.orig_from.unwrap_or(seg.from);
    let eff_end = meta
        .orig_span_beats
        .map_or(seg.end_beat, |span| eff_start + span);
    let eff_to = meta.orig_to.unwrap_or(seg.to);
    (eff_start, eff_from, eff_end, eff_to)
}

#[must_use]
fn eval_segment_at_split_beat(
    seg: &AutomationSegment,
    ev: &ScheduledEvent,
    split_beat: f64,
) -> f64 {
    let (eff_start, eff_from, eff_end, eff_to) = resolve_full_segment_coords(seg, ev);
    let progress = span_progress(eff_start, eff_end, split_beat);
    let is_db_unit = ev.params.get(KEY_UNIT).and_then(serde_json::Value::as_str) == Some(UNIT_DB);
    if is_db_unit {
        f64::from(seg.shape.db_value_at(eff_from, eff_to, progress))
    } else {
        f64::from(seg.shape.value_at_with_log_hz(
            eff_from,
            eff_to,
            progress,
            &seg.parameter,
            seg.is_log_hz(),
        ))
    }
}

fn push_split_section_halves(
    ev: &ScheduledEvent,
    ev_start: f64,
    ev_end: f64,
    lane_start: f64,
    lane_end: f64,
    is_single_point: bool,
    split_out: &mut (Vec<ScheduledEvent>, Vec<ScheduledEvent>),
) {
    let Some(seg) = AutomationSegment::from_event(ev) else {
        return;
    };
    let preserve_orig_coords = ev
        .params
        .get(crate::automation_shape::PARAM_EXPLICIT_CURVE)
        .and_then(serde_json::Value::as_bool)
        == Some(true)
        || ev
            .params
            .contains_key(crate::automation_shape::PARAM_ORIG_END_BEAT)
        || ev
            .params
            .contains_key(crate::automation_shape::PARAM_ORIG_START_BEAT);
    let (eff_start, eff_from, eff_end, eff_to) = resolve_full_segment_coords(&seg, ev);
    if ev_start < lane_start - BEAT_OVERLAP_EPS {
        let mid_val = eval_segment_at_split_beat(&seg, ev, lane_start);
        let mut left_ev = ev.clone();
        if preserve_orig_coords {
            left_ev.params.insert(
                crate::automation_shape::PARAM_ORIG_START_BEAT.to_string(),
                serde_json::Value::from(eff_start),
            );
            left_ev.params.insert(
                crate::automation_shape::PARAM_ORIG_FROM.to_string(),
                serde_json::Value::from(f64::from(eff_from)),
            );
            left_ev.params.insert(
                crate::automation_shape::PARAM_ORIG_END_BEAT.to_string(),
                serde_json::Value::from(eff_end),
            );
            left_ev.params.insert(
                crate::automation_shape::PARAM_ORIG_TO.to_string(),
                serde_json::Value::from(f64::from(eff_to)),
            );
        }
        left_ev.params.insert(
            KEY_END_BEAT.to_string(),
            serde_json::Value::from(lane_start),
        );
        left_ev
            .params
            .insert(KEY_TO.to_string(), serde_json::Value::from(mid_val));
        split_out.0.push(left_ev);
    }
    if !is_single_point && ev_end > lane_end + BEAT_OVERLAP_EPS {
        let mid_val = eval_segment_at_split_beat(&seg, ev, lane_end);
        let mut right_ev = ev.clone();
        right_ev.time_in_beats = lane_end;
        if preserve_orig_coords {
            right_ev.params.insert(
                crate::automation_shape::PARAM_ORIG_START_BEAT.to_string(),
                serde_json::Value::from(eff_start),
            );
            right_ev.params.insert(
                crate::automation_shape::PARAM_ORIG_FROM.to_string(),
                serde_json::Value::from(f64::from(eff_from)),
            );
            right_ev.params.insert(
                crate::automation_shape::PARAM_ORIG_END_BEAT.to_string(),
                serde_json::Value::from(eff_end),
            );
            right_ev.params.insert(
                crate::automation_shape::PARAM_ORIG_TO.to_string(),
                serde_json::Value::from(f64::from(eff_to)),
            );
        }
        right_ev.params.insert(
            KEY_START_BEAT.to_string(),
            serde_json::Value::from(lane_end),
        );
        right_ev
            .params
            .insert(KEY_FROM.to_string(), serde_json::Value::from(mid_val));
        split_out.1.push(right_ev);
    }
}

#[must_use]
fn same_automation_target_node(a: &str, b: &str) -> bool {
    a == b || a.strip_suffix("_filter") == Some(b) || b.strip_suffix("_filter") == Some(a)
}

impl Evaluator {
    #[must_use]
    pub(super) fn has_pre_section_automation(
        &self,
        node_id: &str,
        param_name: &str,
        lane_start: f64,
    ) -> bool {
        let canon_param = canonical_param_name(param_name);
        self.events.iter().any(|ev| {
            ev.event_type == crate::types::constants::EVENT_AUTOMATE
                && ev
                    .params
                    .get(KEY_SOURCE)
                    .and_then(serde_json::Value::as_str)
                    != Some(SOURCE_LANE)
                && same_automation_target_node(&ev.target_id, node_id)
                && canonical_param_name(
                    ev.params
                        .get(KEY_PARAMETER)
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or(""),
                )
                .eq_ignore_ascii_case(&canon_param)
                && ev.time_in_beats < lane_start - BEAT_OVERLAP_EPS
        })
    }

    pub(super) fn schedule_lane_pre_hold(
        &mut self,
        target_id: &str,
        param_name: &str,
        hold_val: f64,
        lane_start: f64,
        unit_tag: Option<&str>,
    ) {
        events_scheduling::schedule_automation(
            target_id,
            param_name,
            AutomationCurve {
                from: hold_val,
                to: hold_val,
                duration_beats: lane_start,
                curve: CURVE_STEP,
            },
            0.0,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        if let Some(last_evt) = self.events.last_mut() {
            last_evt.params.insert(
                KEY_SOURCE.to_string(),
                serde_json::Value::from(SOURCE_LANE_PRE_HOLD),
            );
            if let Some(u) = unit_tag {
                last_evt
                    .params
                    .insert(KEY_UNIT.to_string(), serde_json::Value::from(u));
            }
        }
    }

    /// Evaluates a song automation lane controlling a performance macro (`SPEC.md` §11, `ML.14`)
    /// using an arbitrary meter-aware position converter `pos_to_beats`.
    pub(crate) fn eval_song_macro_automation_lane_with_pos<F>(
        &mut self,
        macro_def: &MacroDef,
        lane: &SongAutomationLaneRow,
        pos_to_beats: F,
        env: &mut Environment,
    ) where
        F: Fn(&crate::ast::SongTimePos) -> f64,
    {
        if lane.points.is_empty() {
            return;
        }
        let mut sorted_points: Vec<_> = lane.points.clone();
        sorted_points.sort_by(|a, b| pos_to_beats(&a.pos).total_cmp(&pos_to_beats(&b.pos)));

        for target in &macro_def.targets {
            self.eval_single_macro_lane_target(
                target,
                &sorted_points,
                &lane.loc,
                &pos_to_beats,
                env,
            );
        }
    }

    fn eval_single_macro_lane_target<F>(
        &mut self,
        target: &MacroTarget,
        sorted_points: &[SongAutomationPoint],
        lane_loc: &SourceLocation,
        pos_to_beats: &F,
        env: &mut Environment,
    ) where
        F: Fn(&crate::ast::SongTimePos) -> f64,
    {
        let (node_id, raw_param) = self.resolve_automation_target_path(&target.path, env);
        let param_name = canonical_param_name(&raw_param).into_owned();
        let min_raw = self.eval_expression(&target.min, env).as_f64();
        let max_raw = self.eval_expression(&target.max, env).as_f64();
        let (min_val, max_val, unit) = self.resolve_macro_target_bounds(
            &node_id,
            &param_name,
            MacroTargetExprBounds {
                raw_path: &target.path,
                min_expr: &target.min,
                max_expr: &target.max,
                min_raw,
                max_raw,
            },
        );
        let tgt_mod = self
            .nodes
            .get(&node_id)
            .map_or("", |n| n.module_type.as_str());
        let is_real_target_node = !tgt_mod.is_empty() && tgt_mod != "MacroTarget";
        let is_db_lin = unit == ParamUnit::Decibels
            && crate::audio_engine_bridge::is_linear_amplitude_param(tgt_mod, &param_name);
        let is_log_hz_non_freq = unit == ParamUnit::Hz
            && min_val > 0.0
            && max_val > 0.0
            && !crate::automation_shape::is_frequency_parameter(&param_name);
        let unit_tag = if is_db_lin {
            Some(UNIT_DB)
        } else if is_log_hz_non_freq {
            Some(UNIT_HZ)
        } else {
            None
        };

        let lane_start = sorted_points.first().map_or(0.0, |p| pos_to_beats(&p.pos));
        let lane_end = sorted_points
            .last()
            .map_or(lane_start, |p| pos_to_beats(&p.pos));
        self.resolve_lane_section_overlap(
            &node_id,
            &param_name,
            &target.path,
            lane_start,
            lane_end,
            lane_loc,
        );

        let fallback_root = (!is_real_target_node)
            .then(|| target.path.split_once('.'))
            .flatten()
            .map(|(r, _)| r)
            .filter(|&r| r != node_id);
        let knob_to_val = |val: &SongAutomationValue| {
            eval_macro_knob_value(min_val, max_val, automation_value_to_f64(val), unit)
        };

        let has_pre_sec_auto = self.has_pre_section_automation(&node_id, &param_name, lane_start);
        if lane_start > BEAT_OVERLAP_EPS
            && !param_name.eq_ignore_ascii_case("bpm")
            && !has_pre_sec_auto
        {
            let first_val = knob_to_val(&sorted_points[0].value);
            self.schedule_lane_pre_hold(&node_id, &param_name, first_val, lane_start, unit_tag);
            if let Some(root) = fallback_root {
                self.schedule_lane_pre_hold(root, &param_name, first_val, lane_start, unit_tag);
            }
        }

        if sorted_points.len() == 1 {
            let p0 = &sorted_points[0];
            let target_val = knob_to_val(&p0.value);
            let t = pos_to_beats(&p0.pos);
            let curve = AutomationCurve {
                from: target_val,
                to: target_val,
                duration_beats: 0.0,
                curve: CURVE_STEP,
            };
            self.schedule_lane_event_with_unit(&node_id, &param_name, curve, t, unit_tag);
            if let Some(root) = fallback_root {
                self.schedule_lane_event_with_unit(root, &param_name, curve, t, unit_tag);
            }
            return;
        }

        for i in 0..sorted_points.len() - 1 {
            let (p1, p2) = (&sorted_points[i], &sorted_points[i + 1]);
            let (t1, t2) = (pos_to_beats(&p1.pos), pos_to_beats(&p2.pos));
            let curve = AutomationCurve {
                from: knob_to_val(&p1.value),
                to: knob_to_val(&p2.value),
                duration_beats: (t2 - t1).max(0.0),
                curve: map_curve_tag(p2.curve.as_deref()),
            };
            self.schedule_lane_event_with_unit(&node_id, &param_name, curve, t1, unit_tag);
            if let Some(root) = fallback_root {
                self.schedule_lane_event_with_unit(root, &param_name, curve, t1, unit_tag);
            }
        }
    }

    pub(super) fn resolve_lane_section_overlap(
        &mut self,
        node_id: &str,
        param_name: &str,
        lane_target: &str,
        lane_start: f64,
        lane_end: f64,
        loc: &SourceLocation,
    ) {
        let canon_param = canonical_param_name(param_name);
        let mut warning_emitted = false;
        let mut split_pair = (Vec::new(), Vec::new());

        for ev in self.events.drain(..) {
            let is_sec_auto = ev.event_type == crate::types::constants::EVENT_AUTOMATE
                && ev
                    .params
                    .get(KEY_SOURCE)
                    .and_then(serde_json::Value::as_str)
                    != Some(SOURCE_LANE);
            let ev_canon = canonical_param_name(
                ev.params
                    .get(KEY_PARAMETER)
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(""),
            );
            let matches_target = same_automation_target_node(&ev.target_id, node_id);

            if is_sec_auto && matches_target && ev_canon.eq_ignore_ascii_case(&canon_param) {
                let ev_start = ev
                    .params
                    .get(KEY_START_BEAT)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(ev.time_in_beats);
                let ev_end = ev
                    .params
                    .get(KEY_END_BEAT)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(ev_start);
                let is_single_point = (lane_end - lane_start).abs() < BEAT_OVERLAP_EPS;
                let is_ev_snap = (ev_end - ev_start).abs() < BEAT_OVERLAP_EPS;
                let eff_lane_end = if is_single_point {
                    ev_end.max(lane_start)
                } else {
                    lane_end
                };
                let (ov_s, ov_e) = if is_ev_snap {
                    (ev_start, ev_end)
                } else {
                    (lane_start.max(ev_start), eff_lane_end.min(ev_end))
                };
                let overlaps = if is_single_point {
                    lane_start >= ev_start - BEAT_OVERLAP_EPS
                        && lane_start <= ev_end + BEAT_OVERLAP_EPS
                } else if is_ev_snap {
                    ev_start >= lane_start - BEAT_OVERLAP_EPS
                        && ev_start <= eff_lane_end + BEAT_OVERLAP_EPS
                } else {
                    ov_s < ov_e - BEAT_OVERLAP_EPS
                };

                if overlaps {
                    if !warning_emitted {
                        self.diagnostics.push(crate::types::Diagnostic::new(
                            format!(
                                "Overlapping automation for '{lane_target}': song lane overrides section ramp over beats {ov_s:.1}..{ov_e:.1}"
                            ),
                            loc.line,
                            loc.column,
                            crate::types::constants::SEVERITY_WARNING,
                        ));
                        warning_emitted = true;
                    }
                    push_split_section_halves(
                        &ev,
                        ev_start,
                        ev_end,
                        lane_start,
                        lane_end,
                        is_single_point,
                        &mut split_pair,
                    );
                    continue;
                }
            }
            split_pair.0.push(ev);
        }

        split_pair.0.extend(split_pair.1);
        self.events = split_pair.0;
    }
}
