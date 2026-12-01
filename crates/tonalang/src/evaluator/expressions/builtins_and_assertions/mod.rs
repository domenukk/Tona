//! Built-in assertions, audio analysis checks, and function call dispatch.

use super::{
    CALLEE_FAST, CALLEE_SLOW, Environment, Evaluator, Expression, HashMap, KW_ROOT, KW_SCALE,
    MAX_TUPLE_VELOCITY, MODULE_LFO, MODULE_SAMPLER, NOTE_VELOCITY_TUPLE_LEN, PARAM_ATTACK,
    PARAM_DECAY, PARAM_RATE, PARAM_RELEASE, PARAM_SAMPLE, PARAM_SUSTAIN, RuntimeValue, String,
    ToString, Vec, events_scheduling, is_note_velocity_tuple, parse_note,
    sections_and_instantiation::SUB_WIN_MARKER_KEY, theory_melody, vec,
};
use crate::evaluator::values::values_are_equal;

#[must_use]
fn unwrap_time_unit_scalar(val: &RuntimeValue) -> &RuntimeValue {
    match val {
        RuntimeValue::ParamLocked { base, params }
            if params.len() == 1
                && params.contains_key(crate::evaluator::expressions::PARAM_TIME_UNIT_TAG) =>
        {
            base.as_ref()
        }
        other => other,
    }
}

#[must_use]
pub(super) fn is_bar_unit_expr(expr: &Expression) -> bool {
    match expr {
        Expression::NumberLiteral { unit: Some(u), .. } => {
            matches!(
                u.to_ascii_lowercase().as_str(),
                "bar" | "bars" | "m" | "measures"
            )
        }
        Expression::MemberAccess { property, .. } => {
            matches!(
                property.to_ascii_lowercase().as_str(),
                "bar" | "bars" | "m" | "measures"
            )
        }
        _ => false,
    }
}

#[must_use]
pub(super) fn is_chord_voicing_or_tuple(items: &[RuntimeValue]) -> bool {
    if is_note_velocity_tuple(items) {
        return true;
    }
    if items.len() == NOTE_VELOCITY_TUPLE_LEN
        && matches!(items[0], RuntimeValue::Array(_))
        && matches!(items[1], RuntimeValue::Number(v) if (0.0..MAX_TUPLE_VELOCITY).contains(&v))
    {
        return true;
    }
    (2..=7).contains(&items.len())
        && items.iter().all(|it| match it {
            RuntimeValue::Number(n) => !n.is_sign_negative() && *n >= MAX_TUPLE_VELOCITY,
            RuntimeValue::Str(s) => parse_note(s).is_some(),
            _ => false,
        })
}

impl Evaluator {
    pub(crate) fn eval_builtin_stack(
        &mut self,
        args: &[Expression],
        env: &mut Environment,
    ) -> RuntimeValue {
        let layers: Vec<RuntimeValue> = args
            .iter()
            .map(|arg| self.eval_expression(arg, env))
            .collect();
        theory_melody::pattern_transforms::build_parallel_pattern(layers)
    }

    pub(crate) fn mark_pre_sub_window_events(
        &mut self,
        win_start: f64,
        win_end: f64,
        marker_key: &str,
    ) {
        for ev in &mut self.events {
            if ev.time_in_beats >= win_start - 1e-6 && ev.time_in_beats < win_end - 1e-6 {
                ev.params
                    .insert(marker_key.to_string(), serde_json::json!(true));
            }
        }
    }

    pub(crate) fn replace_overridden_sub_window_events(
        &mut self,
        win_start: f64,
        win_end: f64,
        marker_key: &str,
    ) {
        let mut overridden_targets = hashbrown::HashSet::new();
        for ev in &mut self.events {
            if ev.time_in_beats >= win_start - 1e-6
                && ev.time_in_beats < win_end - 1e-6
                && !ev.params.contains_key(marker_key)
            {
                if ev.event_type == "note_on" || ev.event_type == "play_chord" {
                    overridden_targets.insert(ev.target_id.clone());
                }
                ev.params
                    .insert(SUB_WIN_MARKER_KEY.to_string(), serde_json::json!(true));
            }
        }
        self.events.retain_mut(|ev| {
            let was_pre_sub = ev.params.remove(marker_key).is_some();
            !(was_pre_sub
                && (ev.event_type == "note_on" || ev.event_type == "play_chord")
                && overridden_targets.contains(&ev.target_id)
                && ev.time_in_beats >= win_start - 1e-6
                && ev.time_in_beats < win_end - 1e-6)
        });
    }

    pub(crate) fn eval_builtin_every(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let interval = args
            .first()
            .map_or(0.0, |first| self.eval_timing_expr_to_beats(first, env));
        let at_offset = named_args
            .and_then(|n| n.get("at").or_else(|| n.get("offset")))
            .map(|e| self.eval_timing_expr_to_beats(e, env));
        let sub_dur_opt = named_args
            .and_then(|n| n.get("dur").or_else(|| n.get("duration")))
            .map(|e| self.eval_timing_expr_to_beats(e, env));
        let is_sub_win = at_offset.is_some() || sub_dur_opt.is_some();
        let rel_offset = at_offset.unwrap_or(0.0);
        let bpb = self.beats_per_bar.max(1.0);
        let sub_dur = sub_dur_opt.unwrap_or_else(|| {
            if at_offset.is_some() {
                (interval - rel_offset).max(0.0).min(bpb)
            } else {
                interval
            }
        });
        let sec_dur = self.current_section_duration.unwrap_or(0.0);
        if interval > 0.0 && (sec_dur > interval || (is_sub_win && sec_dur >= interval)) {
            let prev_offset = self.current_loop_offset;
            let prev_dur = self.current_section_duration;
            let count = (sec_dur / interval).floor() as usize;
            for idx in 0..count {
                let win_start = prev_offset + (idx as f64) * interval + rel_offset;
                let win_end = win_start + sub_dur;
                let scope_id = self.inline_counter as u64;
                self.inline_counter += 1;
                let marker = alloc::format!("__pre_every_win_{scope_id}");
                if is_sub_win {
                    self.mark_pre_sub_window_events(win_start, win_end, &marker);
                }
                self.current_loop_offset = win_start;
                self.current_section_duration = Some(sub_dur);
                if let Some(action) = args.get(1) {
                    self.eval_expression(action, env);
                }
                if is_sub_win {
                    self.replace_overridden_sub_window_events(win_start, win_end, &marker);
                }
            }
            self.current_loop_offset = prev_offset;
            self.current_section_duration = prev_dur;
        } else if let Some(action) = args.get(1) {
            self.eval_expression(action, env);
        }
        RuntimeValue::Bool(true)
    }

    pub(crate) fn eval_builtin_assert(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let cond_expr = if let Some(first) = args.first() {
            first
        } else if let Some(named) =
            named_args.and_then(|n| n.get("cond").or_else(|| n.get("condition")))
        {
            named
        } else {
            self.diagnostics.push(crate::types::Diagnostic::new(
                "assert() requires at least 1 argument (condition)",
                self.current_call_loc.line,
                self.current_call_loc.column,
                crate::types::constants::SEVERITY_ERROR,
            ));
            return RuntimeValue::Bool(false);
        };

        let cond_val = self.eval_expression(cond_expr, env);
        if cond_val.is_truthy() {
            RuntimeValue::Bool(true)
        } else {
            let msg = if let Some(m_expr) = args
                .get(1)
                .or_else(|| named_args.and_then(|n| n.get("msg").or_else(|| n.get("message"))))
            {
                self.eval_expression(m_expr, env).as_str()
            } else {
                String::new()
            };

            let fail_msg = if msg.is_empty() {
                "Assertion failed: condition evaluated to false".to_string()
            } else {
                alloc::format!("Assertion failed: {msg}")
            };

            self.diagnostics.push(crate::types::Diagnostic::new(
                fail_msg,
                self.current_call_loc.line,
                self.current_call_loc.column,
                crate::types::constants::SEVERITY_ERROR,
            ));
            RuntimeValue::Bool(false)
        }
    }

    pub(crate) fn eval_builtin_assert_eq(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let actual_expr = args.first().or_else(|| {
            named_args.and_then(|n| {
                n.get("actual")
                    .or_else(|| n.get("left"))
                    .or_else(|| n.get("a"))
            })
        });
        let expected_expr = args.get(1).or_else(|| {
            named_args.and_then(|n| {
                n.get("expected")
                    .or_else(|| n.get("right"))
                    .or_else(|| n.get("b"))
            })
        });

        let (Some(act_e), Some(exp_e)) = (actual_expr, expected_expr) else {
            self.diagnostics.push(crate::types::Diagnostic::new(
                "assert_eq() requires 2 arguments (actual, expected)",
                self.current_call_loc.line,
                self.current_call_loc.column,
                crate::types::constants::SEVERITY_ERROR,
            ));
            return RuntimeValue::Bool(false);
        };

        let actual = self.eval_expression(act_e, env);
        let expected = self.eval_expression(exp_e, env);

        if values_are_equal(
            unwrap_time_unit_scalar(&actual),
            unwrap_time_unit_scalar(&expected),
        ) {
            RuntimeValue::Bool(true)
        } else {
            let custom_msg = if let Some(m_expr) = args
                .get(2)
                .or_else(|| named_args.and_then(|n| n.get("msg").or_else(|| n.get("message"))))
            {
                let s = self.eval_expression(m_expr, env).as_str();
                if s.is_empty() {
                    String::new()
                } else {
                    alloc::format!(" - {s}")
                }
            } else {
                String::new()
            };

            let fail_msg = alloc::format!(
                "assert_eq failed: left '{}' != right '{}'{}",
                actual.as_str(),
                expected.as_str(),
                custom_msg
            );

            self.diagnostics.push(crate::types::Diagnostic::new(
                fail_msg,
                self.current_call_loc.line,
                self.current_call_loc.column,
                crate::types::constants::SEVERITY_ERROR,
            ));
            RuntimeValue::Bool(false)
        }
    }

    pub(crate) fn eval_builtin_assert_ne(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let actual_expr = args.first().or_else(|| {
            named_args.and_then(|n| {
                n.get("actual")
                    .or_else(|| n.get("left"))
                    .or_else(|| n.get("a"))
            })
        });
        let expected_expr = args.get(1).or_else(|| {
            named_args.and_then(|n| {
                n.get("expected")
                    .or_else(|| n.get("right"))
                    .or_else(|| n.get("b"))
            })
        });

        let (Some(act_e), Some(exp_e)) = (actual_expr, expected_expr) else {
            self.diagnostics.push(crate::types::Diagnostic::new(
                "assert_ne() requires 2 arguments (actual, expected)",
                self.current_call_loc.line,
                self.current_call_loc.column,
                crate::types::constants::SEVERITY_ERROR,
            ));
            return RuntimeValue::Bool(false);
        };

        let actual = self.eval_expression(act_e, env);
        let expected = self.eval_expression(exp_e, env);

        if values_are_equal(
            unwrap_time_unit_scalar(&actual),
            unwrap_time_unit_scalar(&expected),
        ) {
            let custom_msg = if let Some(m_expr) = args
                .get(2)
                .or_else(|| named_args.and_then(|n| n.get("msg").or_else(|| n.get("message"))))
            {
                let s = self.eval_expression(m_expr, env).as_str();
                if s.is_empty() {
                    String::new()
                } else {
                    alloc::format!(" - {s}")
                }
            } else {
                String::new()
            };

            let fail_msg = alloc::format!(
                "assert_ne failed: left and right both equal '{}'{}",
                actual.as_str(),
                custom_msg
            );

            self.diagnostics.push(crate::types::Diagnostic::new(
                fail_msg,
                self.current_call_loc.line,
                self.current_call_loc.column,
                crate::types::constants::SEVERITY_ERROR,
            ));
            RuntimeValue::Bool(false)
        } else {
            RuntimeValue::Bool(true)
        }
    }

    pub(crate) fn eval_builtin_assert_audio(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let criteria =
            match crate::test_runner::AudioAssertCriteria::from_args(args, named_args, self, env) {
                Ok(c) => c,
                Err(err_msg) => {
                    self.diagnostics.push(crate::types::Diagnostic::new(
                        err_msg,
                        self.current_call_loc.line,
                        self.current_call_loc.column,
                        crate::types::constants::SEVERITY_ERROR,
                    ));
                    return RuntimeValue::Bool(false);
                }
            };

        let target_name = criteria.target.as_deref().unwrap_or("master");
        let graph = self.build_compiled_graph_for_target(criteria.target.as_deref());

        let mut runtime = crate::runtime::AudioRuntime::new(44100.0);
        runtime.bpm = self.bpm;
        runtime.load_graph(graph, false);

        let (left, right) = runtime.render_offline(criteria.duration_seconds as f32);

        let analyzer = crate::analysis::AudioAnalyzer::new(44100.0);
        let report = analyzer.analyze(&left, &right, self.bpm);

        self.last_audio_report = Some(report.clone());

        match criteria.evaluate(&report, target_name) {
            Ok(()) => RuntimeValue::Bool(true),
            Err(failure_msg) => {
                self.diagnostics.push(crate::types::Diagnostic::new(
                    failure_msg,
                    self.current_call_loc.line,
                    self.current_call_loc.column,
                    crate::types::constants::SEVERITY_ERROR,
                ));
                RuntimeValue::Bool(false)
            }
        }
    }

    pub(crate) fn eval_builtin_progression(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let style = if let Some(first) = args.first() {
            self.eval_expression(first, env).as_str()
        } else if let Some(named) = named_args.and_then(|n| n.get("style")) {
            self.eval_expression(named, env).as_str()
        } else {
            "neo_soul".to_string()
        };
        let chords = crate::theory::get_genre_progression(&style);
        let arr = chords
            .iter()
            .map(|s| RuntimeValue::Str(s.to_string()))
            .collect();
        RuntimeValue::Array(arr)
    }

    pub(crate) fn eval_builtin_adsr_fn(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        const DEFAULT_ADSR_ATTACK_S: f64 = 0.01;
        const DEFAULT_ADSR_DECAY_S: f64 = 0.1;
        const DEFAULT_ADSR_SUSTAIN: f64 = 0.7;
        const DEFAULT_ADSR_RELEASE_S: f64 = 0.3;

        let env_mod = crate::types::constants::MODULE_ENVELOPE;
        let mut params: HashMap<String, serde_json::Value> = HashMap::new();
        if let Some(named) = named_args {
            let mut sorted_named: Vec<(&String, &Expression)> = named.iter().collect();
            sorted_named.sort_by_key(|(k, _)| k.as_str());
            for (name, expr) in sorted_named {
                let resolved = crate::audio_engine_bridge::resolve_parameter_name(env_mod, name);
                let value = crate::evaluator::routing_graph::tempo_synced_beat_bar_time_literal(
                    env_mod,
                    &resolved,
                    expr,
                    self.bpm,
                    self.beats_per_bar,
                )
                .unwrap_or_else(|| self.eval_param_value(env_mod, &resolved, expr, env));
                params.insert(resolved, value.to_json_val());
            }
        }
        let call = crate::evaluator::positional_args::PositionalCall {
            canonical: env_mod,
            callee: env_mod,
            args,
            leading_variant_args: 0,
        };
        self.bind_positional_args(&call, &mut params, env);

        let mut map: HashMap<String, RuntimeValue> = params
            .into_iter()
            .map(|(name, value)| (name, RuntimeValue::from_json_param(&value)))
            .collect();
        map.entry(PARAM_ATTACK.to_string())
            .or_insert(RuntimeValue::Number(DEFAULT_ADSR_ATTACK_S));
        map.entry(PARAM_DECAY.to_string())
            .or_insert(RuntimeValue::Number(DEFAULT_ADSR_DECAY_S));
        map.entry(PARAM_SUSTAIN.to_string())
            .or_insert(RuntimeValue::Number(DEFAULT_ADSR_SUSTAIN));
        map.entry(PARAM_RELEASE.to_string())
            .or_insert(RuntimeValue::Number(DEFAULT_ADSR_RELEASE_S));
        RuntimeValue::Object(map)
    }

    /// `Lfo(...)` as a modulator value (`wob = Lfo(rate: 1/8, shape: #triangle)`, or inline
    /// `cutoff: 800.hz + Lfo(2.hz) * 350.hz`). Arguments bind to the `Lfo` module's declared
    /// parameters exactly like any constructor (SPEC §8.2); the cable that uses the value turns
    /// every bound parameter into the modulator node's settings.
    pub(crate) fn eval_builtin_lfo_fn(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let mut params: HashMap<String, serde_json::Value> = HashMap::new();
        if let Some(named) = named_args {
            for (name, expr) in named {
                let value = self.eval_param_value(MODULE_LFO, name, expr, env);
                params.insert(name.clone(), value.to_json_val());
            }
        }
        let call = crate::evaluator::positional_args::PositionalCall {
            canonical: MODULE_LFO,
            callee: MODULE_LFO,
            args,
            leading_variant_args: 0,
        };
        self.bind_positional_args(&call, &mut params, env);
        let mut map: HashMap<String, RuntimeValue> = params
            .into_iter()
            .map(|(name, value)| (name, RuntimeValue::from_json_param(&value)))
            .collect();
        // `rate` marks the object as a modulator for cables (`is_modulator_value`).
        map.entry(PARAM_RATE.to_string()).or_insert_with(|| {
            RuntimeValue::Number(
                crate::audio_engine_bridge::module_registry()
                    .get_parameter_definition(MODULE_LFO, PARAM_RATE)
                    .map_or(0.0, |definition| f64::from(definition.default)),
            )
        });
        RuntimeValue::Object(map)
    }

    pub(crate) fn eval_builtin_euclid_fn(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let hits =
            if let Some(named) = named_args.and_then(|n| n.get("hits").or_else(|| n.get("k"))) {
                self.eval_expression(named, env).as_f64() as usize
            } else if let Some(first) = args.first() {
                self.eval_expression(first, env).as_f64() as usize
            } else {
                3
            };

        let steps =
            if let Some(named) = named_args.and_then(|n| n.get("steps").or_else(|| n.get("n"))) {
                self.eval_expression(named, env).as_f64() as usize
            } else if let Some(second) = args.get(1) {
                self.eval_expression(second, env).as_f64() as usize
            } else {
                8
            };

        let offset = if let Some(named) = named_args.and_then(|n| {
            n.get("offset")
                .or_else(|| n.get("rotation"))
                .or_else(|| n.get("rotate"))
        }) {
            self.eval_expression(named, env).as_f64() as i64
        } else if let Some(third) = args.get(2) {
            self.eval_expression(third, env).as_f64() as i64
        } else {
            0
        };

        let mut rhythm = crate::theory::generate_euclidean_rhythm(hits, steps);
        if !rhythm.is_empty() && offset != 0 {
            let len = rhythm.len() as i64;
            let norm_offset = ((offset % len) + len) % len;
            rhythm.rotate_right(norm_offset as usize);
        }
        RuntimeValue::Pattern(rhythm)
    }

    pub(crate) fn eval_builtin_choose(
        &mut self,
        args: &[Expression],
        env: &mut Environment,
    ) -> RuntimeValue {
        if let Some(first) = args.first() {
            let val = self.eval_expression(first, env);
            if let RuntimeValue::Array(items) = val
                && !items.is_empty()
            {
                let weights_opt = args.get(1).and_then(|second| {
                    if let RuntimeValue::Array(weights) = self.eval_expression(second, env) {
                        Some(
                            weights
                                .iter()
                                .map(RuntimeValue::as_f64)
                                .collect::<Vec<f64>>(),
                        )
                    } else {
                        None
                    }
                });
                let idx = self
                    .rng
                    .sample_weighted_index(weights_opt.as_deref(), items.len());
                return items[idx].clone();
            }
        }
        RuntimeValue::Number(0.0)
    }

    pub(crate) fn eval_builtin_rand(
        &mut self,
        args: &[Expression],
        env: &mut Environment,
    ) -> RuntimeValue {
        let min = if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64()
        } else {
            0.0
        };
        let max = if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64()
        } else {
            1.0
        };
        let val = min + self.rng.next_f64() * (max - min);
        RuntimeValue::Number(val)
    }

    pub(crate) fn eval_builtin_tempo_ramp(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let from_bpm = if let Some(named) = named_args.and_then(|n| n.get("from")) {
            self.eval_expression(named, env).as_f64()
        } else if args.len() >= 2
            && let Some(first) = args.first()
        {
            self.eval_expression(first, env).as_f64()
        } else {
            self.bpm
        };
        let to_bpm =
            if let Some(named) = named_args.and_then(|n| n.get("to").or_else(|| n.get("bpm"))) {
                self.eval_expression(named, env).as_f64()
            } else if let Some(second_or_first) = args.get(1).or_else(|| args.first()) {
                self.eval_expression(second_or_first, env).as_f64()
            } else {
                self.bpm * 1.2
            };
        let dur_beats = if let Some(named) =
            named_args.and_then(|n| n.get("dur").or_else(|| n.get("duration")))
        {
            self.eval_expression(named, env).as_f64()
        } else if let Some(third) = args.get(2) {
            self.eval_expression(third, env).as_f64()
        } else {
            self.current_section_duration.unwrap_or(4.0)
        };
        let start_offset = if let Some(bar_expr) = named_args.and_then(|n| n.get("bar")) {
            (self.eval_expression(bar_expr, env).as_f64() - 1.0).max(0.0) * 4.0
        } else if let Some(start_expr) =
            named_args.and_then(|n| n.get("start").or_else(|| n.get("at")))
        {
            self.eval_expression(start_expr, env).as_f64().max(0.0)
        } else {
            self.current_loop_offset
        };
        events_scheduling::schedule_tempo_ramp(
            from_bpm,
            to_bpm,
            dur_beats,
            start_offset,
            &mut self.events,
            &mut self.current_loop_duration,
        );
        RuntimeValue::Number(to_bpm)
    }

    pub(crate) fn resolve_multisample_zone_map(
        &mut self,
        map: HashMap<String, RuntimeValue>,
        loc: &crate::types::SourceLocation,
        env: &Environment,
    ) -> serde_json::Value {
        let mut entries: alloc::vec::Vec<(String, RuntimeValue)> = map.into_iter().collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let mut json_map = serde_json::Map::with_capacity(entries.len());
        for (k, v) in entries {
            let json_val = match v {
                RuntimeValue::Str(path_str) => {
                    let resolved = self.resolve_sample_or_emit_diagnostic(&path_str, loc, env);
                    serde_json::Value::String(resolved)
                }
                other => other.to_json_val(),
            };
            json_map.insert(k, json_val);
        }
        serde_json::Value::Object(json_map)
    }

    pub(crate) fn eval_builtin_multisample(
        &mut self,
        callee_lower: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let node_id = alloc::format!("{}_{}", callee_lower, self.inline_counter);
        self.inline_counter += 1;
        let mut params = HashMap::new();
        if let Some(first) = args.first() {
            let first_val = self.eval_expression(first, env);
            match first_val {
                RuntimeValue::Object(map) => {
                    let zones_val = self.resolve_multisample_zone_map(map, first.location(), env);
                    params.insert("zones".to_string(), zones_val);
                }
                RuntimeValue::Str(s) => {
                    let resolved =
                        self.resolve_sample_or_emit_diagnostic(&s, first.location(), env);
                    params.insert(
                        PARAM_SAMPLE.to_string(),
                        serde_json::Value::String(resolved),
                    );
                }
                RuntimeValue::NodeRef(ref src_id) => {
                    if let Some(src_cfg) = self.nodes.get(src_id) {
                        params.extend(src_cfg.params.iter().map(|(k, v)| (k.clone(), v.clone())));
                    } else {
                        params.insert(PARAM_SAMPLE.to_string(), serde_json::json!(src_id));
                    }
                    if src_id.starts_with("resample_") {
                        self.nodes.remove(src_id);
                        self.connections
                            .retain(|c| c.source_id != *src_id && c.target_id != *src_id);
                    }
                }
                _ => {}
            }
        }
        if let Some(n_args) = named_args {
            let mut sorted_n_args: Vec<(&String, &Expression)> = n_args.iter().collect();
            sorted_n_args.sort_by_key(|(k, _)| k.as_str());
            for (k, v) in sorted_n_args {
                if matches!(k.as_str(), "slices" | "slice" | "slice_count") {
                    let evaluated = self.eval_expression(v, env);
                    let count = evaluated.as_f64().round().clamp(1.0, 256.0) as usize;
                    params.insert(
                        crate::types::constants::PARAM_SLICE_COUNT.to_string(),
                        serde_json::Value::from(count),
                    );
                } else {
                    let raw_val = self.eval_node_param_with_inline_modulation(
                        MODULE_SAMPLER,
                        &node_id,
                        k,
                        v,
                        env,
                    );
                    crate::evaluator::routing_graph::insert_normalized_node_param(
                        MODULE_SAMPLER,
                        k,
                        raw_val,
                        matches!(v, Expression::NoteLiteral { .. }),
                        &mut params,
                    );
                }
            }
        }
        self.nodes.insert(
            node_id.clone(),
            crate::types::AudioNodeConfig {
                id: node_id.clone(),
                module_type: MODULE_SAMPLER.to_string(),
                params,
            },
        );
        self.connections.push(crate::types::AudioConnection::audio(
            &node_id,
            crate::types::constants::NODE_OUT,
        ));
        RuntimeValue::NodeRef(node_id)
    }
}

mod generative_and_user_fn;
