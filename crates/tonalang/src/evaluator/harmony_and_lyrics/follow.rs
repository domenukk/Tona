//! Chord-relative `.follow(harmony, [...])` step extraction, `<...>` degree-cluster expansion,
//! per-voice `@v` / `:n` / lock handling, and invalid-degree diagnostics (`SPEC.md` §5, §7).

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use hashbrown::HashMap;

use super::HARMONY_BEAT_EPSILON;
use crate::{
    evaluator::{
        Environment, Evaluator,
        constants::{
            DEFAULT_STEP_GATE, EVENT_NOTE_ON, PARAM_DURATION_BEATS, PARAM_NOTE, PARAM_VELOCITY,
            SEVERITY_ERROR, locked_step_velocity,
        },
        harmony_ssot::{BEATS_PER_WHOLE_NOTE, DEFAULT_LYRIC_GRID_STEP_BEATS, MIN_LYRIC_STEP_BEATS},
        values::RuntimeValue,
        velocity_overshoot::clamp_note_velocity,
    },
    parser::patterns::{
        DEFAULT_PATTERN_BAR_BEATS, PARAM_RELATIVE_STEP, PARAM_STEP_SPAN, StepLengthSpec,
        UNIT_BAR_SCALED_BEATS, ast_step_length_spec, runtime_step_length_spec,
    },
    theory::{HarmonyChordSpan as TheoryChordSpan, resolve_chord_degree},
    types::{Diagnostic, Expression, ScheduledEvent, SourceLocation},
};

/// Triplet grid division multiplier (`2/3`) for `/8t`, `/16t`, etc. (`SPEC.md` §5.3).
const TRIPLET_DIVISION_SCALE: f64 = 2.0 / 3.0;
/// Tolerance for checking whether a numeric literal is an integer chord degree.
const INTEGER_DEGREE_EPSILON: f64 = 1e-6;
/// Minimum proportional sub-step weight inside a `[a b]` bracket subdivision group.
const MIN_SUB_STEP_WEIGHT: f64 = 0.01;
/// Probe C-major chord notes used to validate chord-relative degree tokens independent of active spans.
const PROBE_MAJOR_TRIAD_NOTES: [u8; 3] = [60, 64, 67];

/// One note voice inside a `.follow(harmony, [...])` step or `<...>` degree cluster.
#[derive(Debug, Clone)]
pub struct FollowDegreeVoice {
    pub token: String,
    pub velocity: Option<f64>,
    pub duration: Option<StepLengthSpec>,
    pub extra_locks: HashMap<String, RuntimeValue>,
    pub loc: SourceLocation,
}

/// Classification of a single step on a `.follow(harmony, [...])` pattern grid.
#[derive(Debug, Clone)]
pub enum FollowStepKind {
    Rest,
    Tie,
    Voices(Vec<FollowDegreeVoice>),
    Invalid { token: String, loc: SourceLocation },
}

/// A timed step on a `.follow(harmony, [...])` pattern grid.
#[derive(Debug, Clone)]
pub struct FollowStep {
    pub kind: FollowStepKind,
    pub step_length: StepLengthSpec,
    pub cluster_locks: HashMap<String, RuntimeValue>,
}

impl FollowStep {
    #[must_use]
    fn rest(step_length: StepLengthSpec) -> Self {
        Self {
            kind: FollowStepKind::Rest,
            step_length,
            cluster_locks: HashMap::new(),
        }
    }

    #[must_use]
    fn tie(step_length: StepLengthSpec) -> Self {
        Self {
            kind: FollowStepKind::Tie,
            step_length,
            cluster_locks: HashMap::new(),
        }
    }

    #[must_use]
    fn invalid(token: String, loc: SourceLocation, step_length: StepLengthSpec) -> Self {
        Self {
            kind: FollowStepKind::Invalid { token, loc },
            step_length,
            cluster_locks: HashMap::new(),
        }
    }

    #[must_use]
    const fn voices(
        voices: Vec<FollowDegreeVoice>,
        step_length: StepLengthSpec,
        cluster_locks: HashMap<String, RuntimeValue>,
    ) -> Self {
        Self {
            kind: FollowStepKind::Voices(voices),
            step_length,
            cluster_locks,
        }
    }
}

#[must_use]
fn is_meta_step_lock_key(key: &str) -> bool {
    key == crate::evaluator::values::PARAM_DB_UNIT_TAG
        || matches!(
            key,
            "chord_cluster"
                | "polyrhythm_layers"
                | "duration"
                | "dur"
                | PARAM_STEP_SPAN
                | "velocity"
                | "vel"
                | "vol"
                | PARAM_RELATIVE_STEP
                | "relative_chromatic"
                | "swing_override"
        )
}

#[must_use]
fn is_rest_symbol(trimmed: &str) -> bool {
    matches!(trimmed, "_" | "." | "rest")
}

#[must_use]
fn is_tie_symbol(trimmed: &str) -> bool {
    matches!(trimmed, "~" | "-")
}

#[must_use]
fn parse_rest_run_steps(ident: &str) -> Option<f64> {
    let tail = ident.strip_prefix('_')?;
    if tail.is_empty() || !tail.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    match tail.parse::<f64>() {
        Ok(steps) if steps > 0.0 => Some(steps),
        Ok(_) => None,
        Err(err) => {
            tracing::trace!(ident = ident, error = %err, "Failed to parse rest run step count");
            None
        }
    }
}

#[must_use]
fn format_signed_walk_delta(delta: f64) -> String {
    let rounded = delta.round() as i32;
    if rounded >= 0 {
        format!("+{rounded}")
    } else {
        format!("{rounded}")
    }
}

#[must_use]
fn format_degree_number(value: f64, unit: Option<&str>) -> String {
    if let Some(u) = unit {
        return format!("{value}{u}");
    }
    if (value - value.round()).abs() <= INTEGER_DEGREE_EPSILON {
        format!("{}", value.round() as i64)
    } else {
        format!("{value}")
    }
}

#[must_use]
fn step_length_weight(spec: StepLengthSpec, grid_step_beats: f64) -> f64 {
    match spec {
        StepLengthSpec::Steps(s) => s.max(MIN_SUB_STEP_WEIGHT),
        StepLengthSpec::Beats(b) => {
            (b / grid_step_beats.max(MIN_LYRIC_STEP_BEATS)).max(MIN_SUB_STEP_WEIGHT)
        }
    }
}

#[must_use]
const fn scale_step_length(spec: StepLengthSpec, factor: f64) -> StepLengthSpec {
    match spec {
        StepLengthSpec::Steps(s) => StepLengthSpec::Steps(s * factor),
        StepLengthSpec::Beats(b) => StepLengthSpec::Beats(b * factor),
    }
}

fn subdivide_group_steps(
    mut sub_steps: Vec<FollowStep>,
    group_length: StepLengthSpec,
    grid_step_beats: f64,
    group_vel: Option<f64>,
    group_locks: &HashMap<String, RuntimeValue>,
    out: &mut Vec<FollowStep>,
) {
    if sub_steps.is_empty() {
        out.push(FollowStep::rest(group_length));
        return;
    }
    let total_weight: f64 = sub_steps
        .iter()
        .map(|s| step_length_weight(s.step_length, grid_step_beats))
        .sum::<f64>()
        .max(MIN_SUB_STEP_WEIGHT);
    for step in &mut sub_steps {
        let w = step_length_weight(step.step_length, grid_step_beats);
        step.step_length = scale_step_length(group_length, w / total_weight);
        if (group_vel.is_some() || !group_locks.is_empty())
            && let FollowStepKind::Voices(ref mut voices) = step.kind
        {
            for voice in voices {
                if voice.velocity.is_none() {
                    voice.velocity = group_vel;
                }
            }
            for (k, v) in group_locks {
                step.cluster_locks
                    .entry(k.clone())
                    .or_insert_with(|| v.clone());
            }
        }
    }
    out.extend(sub_steps);
}

impl Evaluator {
    /// Evaluates `track.follow(harmony, [steps])`, supporting single chord-relative degrees,
    /// `<...>` degree clusters (with per-note `@v`, `:n`, and parameter locks), compound degrees
    /// `10`..`15`, ties `~`, and compile-time error diagnostics on invalid degree tokens.
    pub(crate) fn eval_follow_harmony(
        &mut self,
        target_id: &str,
        velocity: f64,
        steps_expr: &Expression,
        duration_beats: f64,
        env: &mut Environment,
    ) -> RuntimeValue {
        self.mark_track_reads_harmony(target_id);
        let spans = self.active_harmony_spans(duration_beats);
        let (follow_steps, grid_step_beats) = self.extract_follow_steps(steps_expr, env);
        let base_octave_midi = self.resolve_follow_harmony_base_octave(target_id);

        let has_invalid = self.validate_follow_steps(&follow_steps, base_octave_midi);
        if has_invalid || spans.is_empty() || follow_steps.is_empty() || duration_beats <= 0.0 {
            return RuntimeValue::NodeRef(target_id.to_string());
        }

        let grid_step_dur =
            (grid_step_beats / self.current_time_scale.max(1e-9)).max(MIN_LYRIC_STEP_BEATS);
        let mut last_event_range: Option<core::ops::Range<usize>> = None;
        let mut prev_midi: Option<u8> = None;
        let max_steps = ((duration_beats / MIN_LYRIC_STEP_BEATS).ceil() as usize).saturating_add(1);
        let mut beat_rel = 0.0_f64;

        for step_idx in 0..max_steps {
            if beat_rel >= duration_beats - HARMONY_BEAT_EPSILON {
                break;
            }
            let step = &follow_steps[step_idx % follow_steps.len()];
            let step_dur_beats = step
                .step_length
                .to_beats(grid_step_dur, self.current_time_scale)
                .max(MIN_LYRIC_STEP_BEATS);

            match &step.kind {
                FollowStepKind::Rest | FollowStepKind::Invalid { .. } => {
                    last_event_range = None;
                }
                FollowStepKind::Tie => {
                    if let Some(ref range) = last_event_range {
                        for ev_idx in range.clone() {
                            if let Some(ev) = self.events.get_mut(ev_idx)
                                && let Some(dur_val) = ev.params.get_mut(PARAM_DURATION_BEATS)
                            {
                                let cur = dur_val.as_f64().unwrap_or(0.0);
                                *dur_val = serde_json::Value::from(cur + step_dur_beats);
                            }
                        }
                    }
                }
                FollowStepKind::Voices(voices) => {
                    if let Some(span) = Self::harmony_span_at(&spans, beat_rel) {
                        let events_start = self.events.len();
                        let step_locks = if step.cluster_locks.is_empty() {
                            HashMap::new()
                        } else {
                            RuntimeValue::materialize_step_lock_map(
                                &step.cluster_locks,
                                &mut self.rng,
                            )
                        };
                        for voice in voices {
                            let Some(midi) = Self::resolve_ssot_follow_degree(
                                &voice.token,
                                span,
                                base_octave_midi,
                                &mut prev_midi,
                            ) else {
                                continue;
                            };
                            let voice_step_beats = voice.duration.map_or(step_dur_beats, |spec| {
                                spec.to_beats(grid_step_dur, self.current_time_scale)
                                    .max(MIN_LYRIC_STEP_BEATS)
                            });
                            let owned_voice_locks;
                            let materialized_locks = if voice.extra_locks.is_empty() {
                                &step_locks
                            } else {
                                let mut merged = step_locks.clone();
                                merged.extend(RuntimeValue::materialize_step_lock_map(
                                    &voice.extra_locks,
                                    &mut self.rng,
                                ));
                                owned_voice_locks = merged;
                                &owned_voice_locks
                            };
                            let gate_ratio = materialized_locks
                                .get("gate")
                                .map_or(DEFAULT_STEP_GATE, RuntimeValue::as_f64);
                            let note_dur = voice_step_beats * gate_ratio;
                            let vel_lock_opt = materialized_locks
                                .get(PARAM_VELOCITY)
                                .map(RuntimeValue::as_f64)
                                .or(voice.velocity);
                            let raw_vel = vel_lock_opt.map_or(velocity, |v_lock| {
                                locked_step_velocity(v_lock, velocity, self.call_velocity_explicit)
                            });
                            self.push_follow_voice_event(
                                self.current_loop_offset + beat_rel,
                                target_id,
                                f64::from(midi),
                                note_dur,
                                clamp_note_velocity(raw_vel),
                                materialized_locks,
                            );
                        }
                        last_event_range = (events_start < self.events.len())
                            .then_some(events_start..self.events.len());
                    } else {
                        last_event_range = None;
                    }
                }
            }

            beat_rel += step_dur_beats;
        }

        self.current_loop_duration = self
            .current_loop_duration
            .max(self.current_loop_offset + duration_beats);
        RuntimeValue::NodeRef(target_id.to_string())
    }

    fn push_follow_voice_event(
        &mut self,
        time_in_beats: f64,
        target_id: &str,
        midi_note: f64,
        duration_beats: f64,
        velocity: f64,
        extra_locks: &HashMap<String, RuntimeValue>,
    ) {
        let mut params = HashMap::new();
        params.insert(PARAM_NOTE.to_string(), serde_json::Value::from(midi_note));
        params.insert(
            PARAM_DURATION_BEATS.to_string(),
            serde_json::Value::from(duration_beats),
        );
        params.insert(
            PARAM_VELOCITY.to_string(),
            serde_json::Value::from(velocity),
        );
        for (k, v) in extra_locks {
            if k == "gate" || k == PARAM_VELOCITY {
                continue;
            }
            let (norm_k, norm_v) = Self::normalize_param_lock_entry(k, v);
            let preserve_raw = norm_k != *k;
            params.insert(norm_k, norm_v);
            if preserve_raw {
                params.insert(k.clone(), v.to_json_val());
            }
        }
        self.events.push(ScheduledEvent {
            time_in_beats,
            target_id: target_id.to_string(),
            event_type: EVENT_NOTE_ON.to_string(),
            params,
            source_spans: Vec::new(),
        });
    }

    fn validate_follow_steps(&mut self, follow_steps: &[FollowStep], base_octave_midi: u8) -> bool {
        let probe_span = TheoryChordSpan {
            start_beat: 0.0,
            end_beat: DEFAULT_PATTERN_BAR_BEATS,
            root_pc: 0,
            midi_notes: PROBE_MAJOR_TRIAD_NOTES.to_vec(),
            symbol: "C".to_string(),
        };
        let mut has_invalid = false;
        for step in follow_steps {
            match &step.kind {
                FollowStepKind::Rest | FollowStepKind::Tie => {}
                FollowStepKind::Invalid { token, loc } => {
                    has_invalid = true;
                    self.emit_invalid_follow_degree_diag(token, loc);
                }
                FollowStepKind::Voices(voices) => {
                    for voice in voices {
                        let trimmed = voice.token.trim();
                        if resolve_chord_degree(&probe_span, trimmed, None, base_octave_midi)
                            .is_none()
                        {
                            has_invalid = true;
                            self.emit_invalid_follow_degree_diag(trimmed, &voice.loc);
                        }
                    }
                }
            }
        }
        has_invalid
    }

    fn emit_invalid_follow_degree_diag(&mut self, token: &str, loc: &SourceLocation) {
        let display_tok = if token.is_empty() { "<empty>" } else { token };
        self.diagnostics.push(Diagnostic::new(
            format!(
                "Invalid chord-relative degree '{display_tok}' in `.follow(harmony, ...)` (expected 1..15, b2..b15, #2..#14, maj7, or +/-walk)"
            ),
            loc.line.max(1),
            loc.column.max(1),
            SEVERITY_ERROR,
        ));
    }

    pub(crate) fn extract_follow_steps(
        &mut self,
        steps_expr: &Expression,
        env: &mut Environment,
    ) -> (Vec<FollowStep>, f64) {
        self.extract_follow_steps_with_grid(steps_expr, DEFAULT_LYRIC_GRID_STEP_BEATS, env)
    }

    fn extract_follow_steps_with_grid(
        &mut self,
        steps_expr: &Expression,
        grid_step_beats: f64,
        env: &mut Environment,
    ) -> (Vec<FollowStep>, f64) {
        if let Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } = steps_expr
        {
            if operator == "/"
                && let Some(div_beats) = self.resolve_follow_grid_division(right, env)
            {
                let (steps, _) = self.extract_follow_steps_with_grid(left, div_beats, env);
                return (steps, div_beats);
            }
            if operator == "*" {
                let (base_steps, eff_grid) =
                    self.extract_follow_steps_with_grid(left, grid_step_beats, env);
                let count = self.eval_expression(right, env).as_f64().round().max(1.0) as usize;
                let mut repeated = Vec::with_capacity(base_steps.len() * count);
                for _ in 0..count {
                    repeated.extend(base_steps.iter().cloned());
                }
                return (repeated, eff_grid);
            }
        }

        if let Expression::ArrayLiteral { elements, .. } = steps_expr {
            let mut out = Vec::with_capacity(elements.len());
            for el in elements {
                self.append_follow_ast_element(el, grid_step_beats, &mut out, env);
            }
            return (out, grid_step_beats);
        }

        let fallback_loc = steps_expr.location().clone();
        let evaluated = self.eval_expression(steps_expr, env);
        let mut out = Vec::new();
        match evaluated {
            RuntimeValue::Array(arr) => {
                for v in &arr {
                    Self::append_follow_runtime_element(
                        v,
                        grid_step_beats,
                        &fallback_loc,
                        &mut out,
                    );
                }
            }
            other => {
                Self::append_follow_runtime_element(
                    &other,
                    grid_step_beats,
                    &fallback_loc,
                    &mut out,
                );
            }
        }
        (out, grid_step_beats)
    }

    fn resolve_follow_grid_division(
        &mut self,
        right: &Expression,
        env: &mut Environment,
    ) -> Option<f64> {
        let is_triplet = if let Expression::NumberLiteral { unit: Some(u), .. } = right {
            if u.eq_ignore_ascii_case("t") || u.eq_ignore_ascii_case("triplet") {
                true
            } else {
                return None;
            }
        } else {
            false
        };
        let denom = self.eval_expression(right, env).as_f64();
        if !denom.is_finite() || denom <= 0.0 {
            return None;
        }
        let triplet_scale = if is_triplet {
            TRIPLET_DIVISION_SCALE
        } else {
            1.0
        };
        Some((BEATS_PER_WHOLE_NOTE / denom) * triplet_scale)
    }

    fn append_follow_ast_element(
        &mut self,
        el: &Expression,
        grid_step_beats: f64,
        out: &mut Vec<FollowStep>,
        env: &mut Environment,
    ) {
        if let Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } = el
            && operator == "*"
        {
            let count = self.eval_expression(right, env).as_f64().round().max(1.0) as usize;
            for _ in 0..count {
                self.append_follow_ast_element(left, grid_step_beats, out, env);
            }
            return;
        }

        let step_length = self.meter_aware_ast_step_length(el);
        let core_el = Self::strip_ast_step_division(el);

        if let Expression::ArrayLiteral { elements, .. } = core_el {
            let mut sub_steps = Vec::with_capacity(elements.len());
            for sub_el in elements {
                self.append_follow_ast_element(sub_el, grid_step_beats, &mut sub_steps, env);
            }
            let empty_locks = HashMap::new();
            subdivide_group_steps(
                sub_steps,
                step_length,
                grid_step_beats,
                None,
                &empty_locks,
                out,
            );
            return;
        }

        if let Expression::ParamLock {
            target,
            params,
            loc,
        } = core_el
            && let Expression::ArrayLiteral { elements, .. } = target.as_ref()
        {
            let (outer_vel, outer_locks) = self.eval_follow_lock_map(params, env);
            if params.contains_key("chord_cluster") {
                if elements.is_empty() {
                    out.push(FollowStep::invalid(
                        "<>".to_string(),
                        loc.clone(),
                        step_length,
                    ));
                    return;
                }
                let empty_locks = HashMap::new();
                let mut voices = Vec::with_capacity(elements.len());
                for sub_el in elements {
                    voices.push(self.extract_follow_voice_ast(
                        sub_el,
                        outer_vel,
                        &empty_locks,
                        true,
                        env,
                    ));
                }
                out.push(FollowStep::voices(voices, step_length, outer_locks));
                return;
            }
            if !params.contains_key("polyrhythm_layers") {
                let mut sub_steps = Vec::with_capacity(elements.len());
                for sub_el in elements {
                    self.append_follow_ast_element(sub_el, grid_step_beats, &mut sub_steps, env);
                }
                subdivide_group_steps(
                    sub_steps,
                    step_length,
                    grid_step_beats,
                    outer_vel,
                    &outer_locks,
                    out,
                );
                return;
            }
        }

        if let Some(rest_or_tie) = Self::classify_ast_rest_or_tie(core_el, step_length) {
            out.push(rest_or_tie);
            return;
        }

        let empty_locks = HashMap::new();
        let voice = self.extract_follow_voice_ast(core_el, None, &empty_locks, false, env);
        if voice.token.trim().is_empty() {
            out.push(FollowStep::invalid(String::new(), voice.loc, step_length));
        } else {
            out.push(FollowStep::voices(vec![voice], step_length, empty_locks));
        }
    }

    #[must_use]
    fn strip_ast_step_division(mut el: &Expression) -> &Expression {
        while let Expression::BinaryExpression { operator, left, .. } = el {
            if matches!(operator.as_str(), "/" | "*") {
                el = left;
            } else {
                break;
            }
        }
        el
    }

    fn meter_aware_ast_step_length(&self, el: &Expression) -> StepLengthSpec {
        if let Expression::ParamLock { params, .. } = el
            && !params.contains_key(PARAM_STEP_SPAN)
            && let Some(Expression::NumberLiteral {
                value,
                unit: Some(u),
                ..
            }) = params.get("duration").or_else(|| params.get("dur"))
            && u == UNIT_BAR_SCALED_BEATS
        {
            let meter_scale = self.beats_per_bar / DEFAULT_PATTERN_BAR_BEATS;
            return StepLengthSpec::Beats(*value * meter_scale);
        }
        ast_step_length_spec(el)
    }

    fn classify_ast_rest_or_tie(
        el: &Expression,
        step_length: StepLengthSpec,
    ) -> Option<FollowStep> {
        match el {
            Expression::Identifier { name, .. } => {
                if let Some(steps) = parse_rest_run_steps(name.as_str()) {
                    return Some(FollowStep::rest(StepLengthSpec::Steps(steps)));
                }
                let trimmed = name.trim();
                if is_rest_symbol(trimmed) {
                    return Some(FollowStep::rest(step_length));
                }
                if is_tie_symbol(trimmed) {
                    return Some(FollowStep::tie(step_length));
                }
                None
            }
            Expression::BinaryExpression { operator, left, .. }
                if matches!(operator.as_str(), "/" | "*") =>
            {
                Self::classify_ast_rest_or_tie(left, step_length)
            }
            Expression::ParamLock { target, .. } => {
                Self::classify_ast_rest_or_tie(target, step_length)
            }
            _ => None,
        }
    }

    fn eval_follow_lock_map(
        &mut self,
        params: &HashMap<String, Expression>,
        env: &mut Environment,
    ) -> (Option<f64>, HashMap<String, RuntimeValue>) {
        let mut vel = None;
        let mut extra = HashMap::new();
        for (k, v_expr) in params {
            let val = self.eval_step_lock_param_expr(k, v_expr, false, env);
            if matches!(k.as_str(), "velocity" | "vel" | "vol") {
                if val.is_per_trigger_lock() {
                    extra.insert(PARAM_VELOCITY.to_string(), val);
                } else {
                    vel = Some(val.as_f64());
                }
            } else if !is_meta_step_lock_key(k) {
                extra.insert(k.clone(), val);
            }
        }
        (vel, extra)
    }

    fn extract_follow_voice_ast(
        &mut self,
        el: &Expression,
        inherited_vel: Option<f64>,
        inherited_locks: &HashMap<String, RuntimeValue>,
        capture_voice_duration: bool,
        env: &mut Environment,
    ) -> FollowDegreeVoice {
        let loc = el.location().clone();
        let explicit_duration = capture_voice_duration
            .then(|| self.explicit_ast_voice_duration(el))
            .flatten();

        match el {
            Expression::BinaryExpression { operator, left, .. }
                if matches!(operator.as_str(), "/" | "*") =>
            {
                let mut inner =
                    self.extract_follow_voice_ast(left, inherited_vel, inherited_locks, false, env);
                inner.duration = explicit_duration;
                inner.loc = loc;
                inner
            }
            Expression::NumberLiteral { value, unit, .. } => FollowDegreeVoice {
                token: format_degree_number(*value, unit.as_deref()),
                velocity: inherited_vel,
                duration: explicit_duration,
                extra_locks: inherited_locks.clone(),
                loc,
            },
            Expression::SliceTransform {
                index, velocity, ..
            } => FollowDegreeVoice {
                token: format!("{index}"),
                velocity: (*velocity).or(inherited_vel),
                duration: explicit_duration,
                extra_locks: inherited_locks.clone(),
                loc,
            },
            Expression::UnaryExpression {
                operator, argument, ..
            } => {
                let token = if let Expression::NumberLiteral {
                    value, unit: None, ..
                } = argument.as_ref()
                    && (*value - value.round()).abs() <= INTEGER_DEGREE_EPSILON
                {
                    format!("{operator}{}", value.round() as i32)
                } else {
                    Self::extract_step_symbol(el)
                };
                FollowDegreeVoice {
                    token,
                    velocity: inherited_vel,
                    duration: explicit_duration,
                    extra_locks: inherited_locks.clone(),
                    loc,
                }
            }
            Expression::ParamLock { target, params, .. } => {
                let (lock_vel, lock_extra) = self.eval_follow_lock_map(params, env);
                let mut merged_locks = inherited_locks.clone();
                merged_locks.extend(lock_extra);
                let eff_vel = lock_vel.or(inherited_vel);

                if let Some(rel_expr) = params.get(PARAM_RELATIVE_STEP) {
                    let delta = self.eval_expression(rel_expr, env).as_f64();
                    return FollowDegreeVoice {
                        token: format_signed_walk_delta(delta),
                        velocity: eff_vel,
                        duration: explicit_duration,
                        extra_locks: merged_locks,
                        loc,
                    };
                }
                let mut inner =
                    self.extract_follow_voice_ast(target, eff_vel, &merged_locks, false, env);
                inner.duration = explicit_duration;
                inner.loc = loc;
                inner
            }
            Expression::Probabilistic { expr: inner, .. } => self.extract_follow_voice_ast(
                inner,
                inherited_vel,
                inherited_locks,
                capture_voice_duration,
                env,
            ),
            _ => FollowDegreeVoice {
                token: Self::extract_step_symbol(el),
                velocity: inherited_vel,
                duration: explicit_duration,
                extra_locks: inherited_locks.clone(),
                loc,
            },
        }
    }

    fn explicit_ast_voice_duration(&self, el: &Expression) -> Option<StepLengthSpec> {
        match el {
            Expression::BinaryExpression { operator, .. }
                if matches!(operator.as_str(), "/" | "*") =>
            {
                Some(self.meter_aware_ast_step_length(el))
            }
            Expression::SliceTransform {
                duration: Some(d), ..
            } => Some(StepLengthSpec::Steps(*d)),
            Expression::ParamLock { target, params, .. } => {
                if params.contains_key(PARAM_STEP_SPAN)
                    || params.contains_key("duration")
                    || params.contains_key("dur")
                {
                    Some(self.meter_aware_ast_step_length(el))
                } else {
                    self.explicit_ast_voice_duration(target)
                }
            }
            Expression::Probabilistic { expr: inner, .. } => {
                self.explicit_ast_voice_duration(inner)
            }
            _ => None,
        }
    }

    fn append_follow_runtime_element(
        val: &RuntimeValue,
        grid_step_beats: f64,
        loc: &SourceLocation,
        out: &mut Vec<FollowStep>,
    ) {
        let step_length = runtime_step_length_spec(val);
        match val {
            RuntimeValue::Array(items) => {
                let mut sub_steps = Vec::with_capacity(items.len());
                for item in items {
                    Self::append_follow_runtime_element(item, grid_step_beats, loc, &mut sub_steps);
                }
                let empty_locks = HashMap::new();
                subdivide_group_steps(
                    sub_steps,
                    step_length,
                    grid_step_beats,
                    None,
                    &empty_locks,
                    out,
                );
            }
            RuntimeValue::ParamLocked { base, params }
                if !params.contains_key("chord_cluster")
                    && !params.contains_key("polyrhythm_layers")
                    && matches!(base.as_ref(), RuntimeValue::Array(_)) =>
            {
                let RuntimeValue::Array(items) = base.as_ref() else {
                    return;
                };
                let (outer_vel, outer_locks) = Self::runtime_follow_lock_map(params);
                let mut sub_steps = Vec::with_capacity(items.len());
                for item in items {
                    Self::append_follow_runtime_element(item, grid_step_beats, loc, &mut sub_steps);
                }
                subdivide_group_steps(
                    sub_steps,
                    step_length,
                    grid_step_beats,
                    outer_vel,
                    &outer_locks,
                    out,
                );
            }
            other => {
                out.push(Self::follow_step_from_runtime_value(other, loc));
            }
        }
    }

    fn follow_step_from_runtime_value(val: &RuntimeValue, loc: &SourceLocation) -> FollowStep {
        let step_length = runtime_step_length_spec(val);
        match val {
            RuntimeValue::Number(n) if *n == 0.0 && n.is_sign_negative() => {
                FollowStep::rest(step_length)
            }
            RuntimeValue::ParamLocked { base, params }
                if params.contains_key("chord_cluster")
                    && matches!(base.as_ref(), RuntimeValue::Array(_)) =>
            {
                let RuntimeValue::Array(items) = base.as_ref() else {
                    return FollowStep::rest(step_length);
                };
                if items.is_empty() {
                    return FollowStep::invalid("<>".to_string(), loc.clone(), step_length);
                }
                let (outer_vel, outer_locks) = Self::runtime_follow_lock_map(params);
                let empty_locks = HashMap::new();
                let voices = items
                    .iter()
                    .map(|item| {
                        Self::follow_voice_from_runtime(item, outer_vel, &empty_locks, true, loc)
                    })
                    .collect();
                FollowStep::voices(voices, step_length, outer_locks)
            }
            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                if let Some(steps) = parse_rest_run_steps(s.trim()) {
                    return FollowStep::rest(StepLengthSpec::Steps(steps));
                }
                let trimmed = s.trim();
                if is_rest_symbol(trimmed) {
                    return FollowStep::rest(step_length);
                }
                if is_tie_symbol(trimmed) {
                    return FollowStep::tie(step_length);
                }
                let empty = HashMap::new();
                let voice = Self::follow_voice_from_runtime(val, None, &empty, false, loc);
                if voice.token.trim().is_empty() {
                    FollowStep::invalid(String::new(), loc.clone(), step_length)
                } else {
                    FollowStep::voices(vec![voice], step_length, empty)
                }
            }
            RuntimeValue::ParamLocked { base, .. } => {
                if matches!(base.as_ref(), RuntimeValue::Number(n) if *n == 0.0 && n.is_sign_negative())
                {
                    return FollowStep::rest(step_length);
                }
                if let RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) = base.as_ref() {
                    let trimmed = s.trim();
                    if is_rest_symbol(trimmed) {
                        return FollowStep::rest(step_length);
                    }
                    if is_tie_symbol(trimmed) {
                        return FollowStep::tie(step_length);
                    }
                }
                let empty = HashMap::new();
                let voice = Self::follow_voice_from_runtime(val, None, &empty, false, loc);
                FollowStep::voices(vec![voice], step_length, empty)
            }
            _ => {
                let empty = HashMap::new();
                let voice = Self::follow_voice_from_runtime(val, None, &empty, false, loc);
                if voice.token.trim().is_empty() {
                    FollowStep::invalid(String::new(), loc.clone(), step_length)
                } else {
                    FollowStep::voices(vec![voice], step_length, empty)
                }
            }
        }
    }

    fn runtime_follow_lock_map(
        params: &HashMap<String, RuntimeValue>,
    ) -> (Option<f64>, HashMap<String, RuntimeValue>) {
        let mut vel = None;
        let mut extra = HashMap::new();
        for (k, v) in params {
            if matches!(k.as_str(), "velocity" | "vel" | "vol") {
                if v.is_per_trigger_lock() {
                    extra.insert(PARAM_VELOCITY.to_string(), v.clone());
                } else {
                    vel = Some(v.as_f64());
                }
            } else if !is_meta_step_lock_key(k) {
                extra.insert(k.clone(), v.clone());
            }
        }
        (vel, extra)
    }

    fn follow_voice_from_runtime(
        val: &RuntimeValue,
        inherited_vel: Option<f64>,
        inherited_locks: &HashMap<String, RuntimeValue>,
        capture_voice_duration: bool,
        loc: &SourceLocation,
    ) -> FollowDegreeVoice {
        let explicit_duration = capture_voice_duration
            .then(|| Self::explicit_runtime_voice_duration(val))
            .flatten();
        match val {
            RuntimeValue::Number(n) => FollowDegreeVoice {
                token: format_degree_number(*n, None),
                velocity: inherited_vel,
                duration: explicit_duration,
                extra_locks: inherited_locks.clone(),
                loc: loc.clone(),
            },
            RuntimeValue::SliceTransform {
                index, velocity, ..
            } => FollowDegreeVoice {
                token: format!("{index}"),
                velocity: (*velocity).or(inherited_vel),
                duration: explicit_duration,
                extra_locks: inherited_locks.clone(),
                loc: loc.clone(),
            },
            RuntimeValue::RelativeStep { delta, .. } => FollowDegreeVoice {
                token: format_signed_walk_delta(*delta),
                velocity: inherited_vel,
                duration: explicit_duration,
                extra_locks: inherited_locks.clone(),
                loc: loc.clone(),
            },
            RuntimeValue::ParamLocked { base, params } => {
                let (lock_vel, lock_extra) = Self::runtime_follow_lock_map(params);
                let mut merged = inherited_locks.clone();
                merged.extend(lock_extra);
                let eff_vel = lock_vel.or(inherited_vel);
                if let Some(rel) = params.get(PARAM_RELATIVE_STEP) {
                    return FollowDegreeVoice {
                        token: format_signed_walk_delta(rel.as_f64()),
                        velocity: eff_vel,
                        duration: explicit_duration,
                        extra_locks: merged,
                        loc: loc.clone(),
                    };
                }
                let mut inner = Self::follow_voice_from_runtime(base, eff_vel, &merged, false, loc);
                inner.duration = explicit_duration;
                inner
            }
            other => FollowDegreeVoice {
                token: other.as_str(),
                velocity: inherited_vel,
                duration: explicit_duration,
                extra_locks: inherited_locks.clone(),
                loc: loc.clone(),
            },
        }
    }

    fn explicit_runtime_voice_duration(val: &RuntimeValue) -> Option<StepLengthSpec> {
        match val {
            RuntimeValue::SliceTransform {
                duration: Some(d), ..
            } => Some(StepLengthSpec::Steps(*d)),
            RuntimeValue::ParamLocked { base, params } => {
                if params.contains_key(PARAM_STEP_SPAN)
                    || params.contains_key("duration")
                    || params.contains_key("dur")
                {
                    Some(runtime_step_length_spec(val))
                } else {
                    Self::explicit_runtime_voice_duration(base)
                }
            }
            _ => None,
        }
    }
}
