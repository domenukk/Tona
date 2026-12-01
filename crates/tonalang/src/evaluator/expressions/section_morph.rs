//! Compile-time section morphs: `section #b(..., morph: 4.bars, morph_curve: #scurve) { ... }`.
//!
//! The incoming section starts `morph` beats before the previous section ends, and both
//! sections' events are merged by the shared planner in [`crate::morph`], so a compiled morph
//! sounds exactly like a live `morph_to_section`.

use alloc::{format, string::String, vec::Vec};
use core::ops::Range;

use hashbrown::HashMap;

use crate::{
    evaluator::{Environment, Evaluator},
    morph::{MorphCurve, MorphPlan, MorphSpec, MorphTempo, MorphWindow, morph_events},
    types::{Diagnostic, Expression, ScheduledEvent, constants::SEVERITY_ERROR},
};

/// Section argument holding the morph length (in the incoming section's local time).
pub const ARG_MORPH: &str = "morph";
/// Section argument holding the morph curve (`#scurve`, `#linear`).
pub const ARG_MORPH_CURVE: &str = "morph_curve";
/// Canonical `SPEC.md` §12 alias for [`MorphCurve::SCurve`].
const MORPH_CURVE_SMOOTH: &str = "smooth";
/// Canonical `SPEC.md` §12 alias for [`MorphCurve::Linear`].
const MORPH_CURVE_LIN: &str = "lin";

#[must_use]
fn parse_section_morph_curve(raw: &str) -> Option<MorphCurve> {
    if let Some(curve) = MorphCurve::parse(raw) {
        return Some(curve);
    }
    match raw
        .trim()
        .trim_start_matches(['#', ':'])
        .to_ascii_lowercase()
        .as_str()
    {
        MORPH_CURVE_SMOOTH => Some(MorphCurve::SCurve),
        MORPH_CURVE_LIN => Some(MorphCurve::Linear),
        _ => None,
    }
}
const ADJACENCY_EPSILON_BEATS: f64 = 1e-6;

/// Timeline span and event range of the most recently finished sequential section.
#[derive(Debug, Clone, PartialEq)]
pub struct SectionSpan {
    /// Recorded section name.
    pub name: String,
    /// Global beat the section starts.
    pub start_beat: f64,
    /// Length in global beats.
    pub dur_beats: f64,
    /// Indices of the section's events in `Evaluator::events`.
    pub events: Range<usize>,
    /// Section beats per song beat.
    pub time_scale: f64,
}

impl SectionSpan {
    fn end_beat(&self) -> f64 {
        self.start_beat + self.dur_beats
    }
}

/// A morph requested by a section's arguments, before it is checked against the timeline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MorphRequest {
    /// Morph length in beats of the incoming section.
    pub length_beats: f64,
    /// Progress shape.
    pub curve: MorphCurve,
    /// Beats per bar of the incoming section.
    pub bar_beats: f64,
    line: usize,
    column: usize,
}

/// A morph whose outgoing events were taken out of the timeline while the incoming section is
/// evaluated.
#[derive(Debug)]
pub struct ActiveMorph {
    plan: MorphPlan,
    outgoing: Vec<ScheduledEvent>,
    outgoing_name: String,
    outgoing_start: f64,
}

/// Where the incoming section sits relative to the previous one.
#[derive(Debug, Clone, Copy)]
pub struct IncomingPlacement {
    /// Start the section would have without the morph.
    pub base_start: f64,
    /// Requested `gap` in beats.
    pub gap: f64,
    /// Requested `overlap` in beats.
    pub overlap: f64,
    /// Length of the incoming section in global beats.
    pub dur_beats: f64,
    /// Section beats per song beat of the incoming section.
    pub time_scale: f64,
}

impl Evaluator {
    /// Reads `morph:` / `morph_curve:`; reports malformed values as errors.
    pub(crate) fn parse_morph_request(
        &mut self,
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> Option<MorphRequest> {
        let morph_expr = named_args.and_then(|n| n.get(ARG_MORPH));
        let curve_expr = named_args.and_then(|n| n.get(ARG_MORPH_CURVE));
        let Some(morph_expr) = morph_expr else {
            if let Some(curve_expr) = curve_expr {
                let loc = curve_expr.location();
                self.morph_error(
                    format!("`{ARG_MORPH_CURVE}` needs `{ARG_MORPH}` on the same section"),
                    loc.line,
                    loc.column,
                );
            }
            return None;
        };
        let loc = morph_expr.location();
        let (line, column) = (loc.line, loc.column);
        let local_beats = self.eval_expression(morph_expr, env).as_f64();
        if local_beats.is_nan() || local_beats <= 0.0 {
            self.morph_error(
                format!("`{ARG_MORPH}` must be a positive length, got {local_beats}"),
                line,
                column,
            );
            return None;
        }
        let curve = match curve_expr {
            None => MorphCurve::default(),
            Some(expr) => {
                let name = self.eval_expression(expr, env).as_str();
                let Some(curve) = parse_section_morph_curve(&name) else {
                    let loc = expr.location();
                    self.morph_error(
                        format!(
                            "Unknown `{ARG_MORPH_CURVE}` '{name}' (expected #{MORPH_CURVE_SMOOTH}, #{MORPH_CURVE_LIN}, #{}, or #{})",
                            MorphCurve::SCURVE_NAME,
                            MorphCurve::LINEAR_NAME
                        ),
                        loc.line,
                        loc.column,
                    );
                    return None;
                };
                curve
            }
        };
        Some(MorphRequest {
            length_beats: local_beats,
            curve,
            bar_beats: self.beats_per_bar,
            line,
            column,
        })
    }

    /// Checks the morph against the previous section and takes that section's events out of
    /// the timeline until the incoming section is evaluated. Returns the incoming start beat.
    pub(crate) fn begin_section_morph(
        &mut self,
        request: MorphRequest,
        placement: IncomingPlacement,
        is_sequential: bool,
    ) -> Option<(f64, ActiveMorph)> {
        if !is_sequential {
            self.morph_error(
                format!(
                    "`{ARG_MORPH}` only joins sequential sections (not `at`, `last` or `pickup`)"
                ),
                request.line,
                request.column,
            );
            return None;
        }
        let Some(previous) = self.last_section_span.clone() else {
            self.morph_error(
                format!("`{ARG_MORPH}` needs a preceding section to morph from"),
                request.line,
                request.column,
            );
            return None;
        };
        let global_base = self.current_loop_offset + placement.base_start;
        let adjacent = (previous.end_beat() - global_base).abs() < ADJACENCY_EPSILON_BEATS;
        let spaced = placement.gap.abs() > ADJACENCY_EPSILON_BEATS
            || placement.overlap.abs() > ADJACENCY_EPSILON_BEATS;
        if !adjacent || spaced {
            self.morph_error(
                format!(
                    "`{ARG_MORPH}` must directly follow the previous section (no `after`, `gap` \
                     or `overlap`)"
                ),
                request.line,
                request.column,
            );
            return None;
        }
        let longest = (previous.dur_beats * previous.time_scale)
            .min(placement.dur_beats * placement.time_scale);
        if request.length_beats > longest + ADJACENCY_EPSILON_BEATS {
            self.morph_error(
                format!(
                    "`{ARG_MORPH}` of {:.2} beats is longer than the sections it joins ({longest:.2} beats)",
                    request.length_beats
                ),
                request.line,
                request.column,
            );
            return None;
        }
        // The window covers the outgoing section's last `length_beats` of its own beats.
        let start_beat = placement.base_start - request.length_beats / previous.time_scale;
        let spec = MorphSpec {
            window: MorphWindow {
                start_beat: self.current_loop_offset + start_beat,
                length_beats: request.length_beats,
                bar_beats: request.bar_beats,
            },
            curve: request.curve,
            tempo: MorphTempo {
                outgoing: previous.time_scale,
                incoming: placement.time_scale,
            },
        };
        let plan = match MorphPlan::new(spec) {
            Ok(plan) => plan,
            Err(error) => {
                self.morph_error(
                    format!("`{ARG_MORPH}`: {error}"),
                    request.line,
                    request.column,
                );
                return None;
            }
        };
        let outgoing = self.events.drain(previous.events).collect();
        let active = ActiveMorph {
            plan,
            outgoing,
            outgoing_name: previous.name,
            outgoing_start: previous.start_beat,
        };
        Some((start_beat, active))
    }

    /// Merges the outgoing section's events with the incoming section's (everything from
    /// `incoming_start` on) through the morph planner, then moves both sections' recorded spans
    /// onto the morph's tempo map. Returns the incoming section's new length in song beats.
    pub(crate) fn finish_section_morph(
        &mut self,
        morph: ActiveMorph,
        incoming_start: usize,
        incoming_name: Option<&str>,
        incoming_dur: f64,
    ) -> f64 {
        let incoming = self.events.split_off(incoming_start);
        self.events
            .extend(morph_events(morph.outgoing, incoming, &morph.plan));

        let window_start = morph.plan.start_beat();
        let incoming_end = morph.plan.warp_incoming(window_start + incoming_dur);
        let incoming_dur = incoming_end - window_start;
        self.recorded_sections.insert(
            morph.outgoing_name,
            (
                morph.outgoing_start,
                morph.plan.end_beat() - morph.outgoing_start,
            ),
        );
        if let Some(name) = incoming_name {
            self.recorded_sections
                .insert(name.into(), (window_start, incoming_dur));
        }
        self.last_section_end = incoming_end;
        incoming_dur
    }

    fn morph_error(&mut self, message: String, line: usize, column: usize) {
        self.diagnostics
            .push(Diagnostic::new(message, line, column, SEVERITY_ERROR));
    }

    pub(crate) fn record_section_parent(&mut self, child_name: &str, base_name: &str) {
        self.section_bodies.insert(
            format!("__parent_sec_{child_name}"),
            Expression::StringLiteral {
                value: base_name.to_string(),
                loc: crate::types::SourceLocation::default(),
            },
        );
    }

    pub(crate) fn record_section_beats_per_bar(&mut self, clean_name: &str, bpb: f64) {
        self.section_time_scales
            .insert(format!("__sec_bpb_{clean_name}"), bpb);
    }

    #[must_use]
    pub(crate) fn lookup_section_beats_per_bar(&self, sec_name: &str) -> Option<f64> {
        let mut cur = Some(sec_name.trim_start_matches(['#', ':']).to_string());
        for _ in 0..16 {
            let name = cur?;
            if let Some(&bpb) = self.section_time_scales.get(&format!("__sec_bpb_{name}")) {
                return Some(bpb);
            }
            cur = self
                .section_bodies
                .get(&format!("__parent_sec_{name}"))
                .and_then(|e| match e {
                    Expression::StringLiteral { value, .. } => Some(value.clone()),
                    _ => None,
                });
        }
        None
    }

    pub(crate) fn resolve_section_initial_beats_per_bar(
        &mut self,
        is_sub_window: bool,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> Option<f64> {
        if let Some(meter_expr) =
            named_args.and_then(|n| n.get("meter").or_else(|| n.get("time_sig")))
            && let Some(bpb) =
                crate::evaluator::values::eval_time_signature_expr(self, meter_expr, env)
        {
            return Some(bpb);
        }
        if is_sub_window {
            return None;
        }
        if let Some(inh_expr) = named_args.and_then(|n| n.get("inherit")) {
            let base_raw = self.eval_expression(inh_expr, env).as_str();
            if let Some(bpb) = self.lookup_section_beats_per_bar(&base_raw) {
                return Some(bpb);
            }
        }
        if let Some(Expression::StringLiteral { value, .. }) = args.first()
            && let Some(bpb) = self.lookup_section_beats_per_bar(value)
        {
            return Some(bpb);
        }
        None
    }

    pub(crate) fn eval_section_body_block(&mut self, action: &Expression, env: &mut Environment) {
        if let Expression::Lambda { body, .. } = action {
            self.eval_expression(body, env);
        } else {
            let act_val = self.eval_expression(action, env);
            if let crate::evaluator::RuntimeValue::Lambda { body, .. } = act_val {
                self.eval_expression(&body, env);
            }
        }
    }

    pub(crate) fn mark_pre_section_events(&mut self, pre_sec_marker_key: &str) {
        for ev in &mut self.events {
            ev.params
                .insert(pre_sec_marker_key.to_string(), serde_json::json!(true));
        }
    }

    pub(crate) fn finish_pre_section_events(
        &mut self,
        pre_sec_marker_key: &str,
        clear_sub_win: bool,
    ) -> usize {
        let total_events = self.events.len();
        let mut section_events_start = total_events;
        for (idx, ev) in self.events.iter_mut().enumerate() {
            let was_pre_sec = ev.params.remove(pre_sec_marker_key).is_some();
            if !was_pre_sec {
                if section_events_start == total_events {
                    section_events_start = idx;
                }
                if clear_sub_win {
                    ev.params
                        .remove(super::sections_and_instantiation::SUB_WIN_MARKER_KEY);
                }
            }
        }
        section_events_start
    }

    pub(crate) fn eval_inherited_section_chain(
        &mut self,
        base_name: &str,
        pre_sec_marker_key: &str,
        win_start: f64,
        win_end: f64,
        inherited_marker_key: &str,
        env: &mut Environment,
    ) {
        let mut chain = Vec::new();
        let mut cur = Some(base_name.to_string());
        for _ in 0..16 {
            let Some(name) = cur else {
                break;
            };
            if chain.contains(&name) {
                break;
            }
            let parent = self
                .section_bodies
                .get(&format!("__parent_sec_{name}"))
                .and_then(|e| match e {
                    Expression::StringLiteral { value, .. } => Some(value.clone()),
                    _ => None,
                });
            chain.push(name);
            cur = parent;
        }
        chain.reverse();
        for (idx, anc_name) in chain.iter().enumerate() {
            let Some(anc_action) = self.section_bodies.get(anc_name).cloned() else {
                continue;
            };
            if idx > 0 {
                for ev in &mut self.events {
                    if !ev.params.contains_key(pre_sec_marker_key) {
                        ev.params
                            .insert(inherited_marker_key.to_string(), serde_json::json!(true));
                        ev.params
                            .remove(super::sections_and_instantiation::SUB_WIN_MARKER_KEY);
                    }
                }
            }
            let prev_anc_bpb = self.beats_per_bar;
            if let Some(anc_bpb) = self.lookup_section_beats_per_bar(anc_name) {
                self.beats_per_bar = anc_bpb;
            }
            let diag_len_before = self.diagnostics.len();
            self.eval_section_body_block(&anc_action, env);
            self.diagnostics.truncate(diag_len_before);
            self.beats_per_bar = prev_anc_bpb;
            if idx > 0 {
                self.deduplicate_inherited_section_events(
                    pre_sec_marker_key,
                    win_start,
                    win_end,
                    inherited_marker_key,
                );
            }
        }
        for ev in &mut self.events {
            if !ev.params.contains_key(pre_sec_marker_key) {
                ev.params
                    .insert(inherited_marker_key.to_string(), serde_json::json!(true));
                ev.params
                    .remove(super::sections_and_instantiation::SUB_WIN_MARKER_KEY);
            }
        }
    }

    pub(crate) fn deduplicate_inherited_section_events(
        &mut self,
        pre_sec_marker_key: &str,
        win_start: f64,
        win_end: f64,
        inherited_marker_key: &str,
    ) {
        let mut overridden_targets = hashbrown::HashSet::new();
        let mut overridden_automations = hashbrown::HashSet::new();
        for ev in &self.events {
            if !ev.params.contains_key(pre_sec_marker_key)
                && !ev.params.contains_key(inherited_marker_key)
                && !ev
                    .params
                    .contains_key(super::sections_and_instantiation::SUB_WIN_MARKER_KEY)
            {
                if ev.event_type == "note_on"
                    || ev.event_type == "play_chord"
                    || ev.event_type == "load_voice_phrase"
                {
                    overridden_targets.insert(ev.target_id.clone());
                } else if ev.event_type == crate::types::constants::EVENT_AUTOMATE
                    && let Some(param) = ev.params.get("parameter").and_then(|v| v.as_str())
                {
                    overridden_automations.insert((ev.target_id.clone(), param.to_string()));
                }
            }
        }
        self.events.retain_mut(|ev| {
            let was_inherited = ev.params.remove(inherited_marker_key).is_some();
            if !was_inherited {
                return true;
            }
            if (ev.event_type == "note_on"
                || ev.event_type == "play_chord"
                || ev.event_type == "load_voice_phrase")
                && overridden_targets.contains(&ev.target_id)
                && ev.time_in_beats
                    >= win_start
                        - super::song_evaluation::section_buckets::MAX_PICKUP_NUDGE_BEATS
                        - 1e-6
                && ev.time_in_beats < win_end - 1e-6
            {
                return false;
            }
            if ev.event_type == crate::types::constants::EVENT_AUTOMATE
                && let Some(param) = ev.params.get("parameter").and_then(|v| v.as_str())
                && overridden_automations.contains(&(ev.target_id.clone(), param.to_string()))
            {
                return false;
            }
            true
        });
    }
}
