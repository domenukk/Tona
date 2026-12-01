//! Expression and function call evaluation for `Tona`.

use alloc::{
    string::{String, ToString},
    vec,
    vec::Vec,
};

use hashbrown::HashMap;

use crate::{
    evaluator::{
        Evaluator,
        constants::{
            CALLEE_AT, CALLEE_AUTOMATE, CALLEE_BPM_RAMP, CALLEE_CHANCE_BLOCK, CALLEE_DOUBLE_TIME,
            CALLEE_EVERY_N, CALLEE_EVERY_NTH, CALLEE_FAST, CALLEE_HALF_TIME, CALLEE_KIT,
            CALLEE_MAYBE, CALLEE_RAND_NOTES, CALLEE_RAND_RHYTHM, CALLEE_RANDOM_NOTES,
            CALLEE_RANDOM_RHYTHM, CALLEE_SCRAMBLE, CALLEE_SECTION, CALLEE_SHUFFLE, CALLEE_SLOW,
            CALLEE_SPEED, CALLEE_TEMPO_RAMP, CALLEE_TRANSITION, CALLEE_USE, DEFAULT_NOTE_GATE,
            KW_EVERY, KW_ROOT, KW_SCALE, METHOD_DRUNK, METHOD_RAMP, METHOD_SWEEP, MODULE_AMPLIFIER,
            MODULE_DRUM_MACHINE, MODULE_LFO, MODULE_SAMPLER, NODE_MASTER, NODE_OUT, PARAM_ATTACK,
            PARAM_CUTOFF, PARAM_DECAY, PARAM_FROM, PARAM_HZ, PARAM_MIDI, PARAM_RATE, PARAM_RELEASE,
            PARAM_SAMPLE, PARAM_SUSTAIN, PARAM_TO, PARAM_TYPE, PARAM_WAVEFORM,
            is_zero_arg_property_macro,
        },
        events_scheduling, routing_graph, theory_melody, transitions,
        values::{self, Environment, RuntimeValue, values_are_equal},
    },
    lexer::LogicalOperator,
    theory::parse_note,
    types::Expression,
};

/// Recognizes a SPEC §0.6 relative pitch-step pattern element: a unary `+`/`-` applied to a
/// number literal. A bare number (no unit) is a diatonic scale-degree step; a `.semitones`/`.st`
/// unit is a chromatic step; `.cents`/`.cent` are chromatic hundredths. Any other unit (e.g.
/// `hz`, `ms`, `db`) is not a relative step. Returns `None` for non-matching expressions.
pub(crate) fn relative_step_from_expr(el: &Expression) -> Option<RuntimeValue> {
    let Expression::UnaryExpression {
        operator, argument, ..
    } = el
    else {
        return None;
    };
    let sign = match operator.as_str() {
        "-" => -1.0,
        "+" => 1.0,
        _ => return None,
    };
    // The operand is either a bare number (`+2`), a number with a lexer-folded unit suffix
    // (`+7semitones`), or a number with a dotted unit member (`+7.semitones`), which the parser
    // represents as `MemberAccess { NumberLiteral, property }`.
    let (value, unit): (f64, Option<&str>) = match argument.as_ref() {
        Expression::NumberLiteral { value, unit, .. } => (*value, unit.as_deref()),
        Expression::MemberAccess {
            object, property, ..
        } => match object.as_ref() {
            Expression::NumberLiteral { value, .. } => (*value, Some(property.as_str())),
            _ => return None,
        },
        _ => return None,
    };
    let (chromatic, delta) = match unit {
        Some("semitones" | "semitone" | "st") => (true, sign * value),
        Some("cents" | "cent") => (true, sign * value / 100.0),
        Some("octave" | "octaves" | "oct") => (true, sign * value * 12.0),
        None => (false, sign * value),
        Some(_) => return None,
    };
    Some(RuntimeValue::RelativeStep { chromatic, delta })
}

/// Element count of a `[note, velocity]` pattern tuple.
pub(crate) const NOTE_VELOCITY_TUPLE_LEN: usize = 2;
/// Exclusive upper bound of a tuple velocity; audible MIDI pitches start here, matching the
/// melody scheduler's note/velocity tuple rule.
pub(crate) const MAX_TUPLE_VELOCITY: f64 = 12.0;

/// Transposes one top-level pattern element by `shift` semitones (SPEC §0.5 `pattern + interval`).
/// Rests, holds and other non-pitch tokens pass through unchanged; chords are transposed
/// note by note and `[note, velocity]` tuples keep their velocity.
pub(crate) fn transpose_pattern_value(value: &RuntimeValue, shift: f64) -> RuntimeValue {
    match value {
        RuntimeValue::Number(midi) if *midi > 0.0 => RuntimeValue::Number(midi + shift),
        RuntimeValue::Str(token) => parse_note(token).map_or_else(
            || value.clone(),
            |note| RuntimeValue::Number(note.midi + shift),
        ),
        RuntimeValue::Array(items) if is_note_velocity_tuple(items) => {
            let mut tuple = items.clone();
            tuple[0] = transpose_pattern_value(&items[0], shift);
            RuntimeValue::Array(tuple)
        }
        RuntimeValue::Array(items) => RuntimeValue::Array(
            items
                .iter()
                .map(|item| transpose_pattern_value(item, shift))
                .collect(),
        ),
        RuntimeValue::ParamLocked { base, params } => RuntimeValue::ParamLocked {
            base: alloc::boxed::Box::new(transpose_pattern_value(base, shift)),
            params: params.clone(),
        },
        _ => value.clone(),
    }
}

pub(crate) fn is_note_velocity_tuple(items: &[RuntimeValue]) -> bool {
    items.len() == NOTE_VELOCITY_TUPLE_LEN
        && !matches!(items[0], RuntimeValue::Array(_))
        && matches!(items[1], RuntimeValue::Number(velocity) if velocity > 0.0 && velocity < MAX_TUPLE_VELOCITY)
}

/// Returns `true` for a `[note_or_chord, velocity]` literal whose second element is a numeric
/// literal velocity (zero included: `[chord, 0.0]` is a rest step).
#[must_use]
fn is_velocity_tuple_literal(elements: &[Expression]) -> bool {
    elements.len() == NOTE_VELOCITY_TUPLE_LEN
        && matches!(
            &elements[1],
            Expression::NumberLiteral { value, unit: None, .. }
                if (0.0..MAX_TUPLE_VELOCITY).contains(value)
        )
}

/// Internal `ParamLocked` metadata key preserving explicit time-unit origin (`ms`, `s`, `beat`, `bar`)
/// on evaluated array elements (e.g. `pts = [150ms, 500ms]; Sample(...).slice(pts)`).
pub(crate) const PARAM_TIME_UNIT_TAG: &str = "__time_unit";

#[must_use]
fn array_time_unit_literal(el: &Expression) -> Option<&str> {
    let raw_unit = match el {
        Expression::NumberLiteral { unit: Some(u), .. } => u.as_str(),
        Expression::MemberAccess {
            object, property, ..
        } if matches!(object.as_ref(), Expression::NumberLiteral { .. }) => property.as_str(),
        _ => return None,
    };
    matches!(
        raw_unit.to_ascii_lowercase().as_str(),
        "ms" | "s" | "sec" | "secs" | "second" | "seconds" | "beat" | "beats" | "bar" | "bars"
    )
    .then_some(raw_unit)
}

#[must_use]
fn wrap_array_db_element(el: &Expression, val: RuntimeValue) -> RuntimeValue {
    if let Some(db_val) = crate::evaluator::decibels::decibel_literal(el) {
        return RuntimeValue::ParamLocked {
            base: alloc::boxed::Box::new(RuntimeValue::Number(db_val)),
            params: HashMap::from([(
                crate::evaluator::values::PARAM_DB_UNIT_TAG.to_string(),
                RuntimeValue::Bool(true),
            )]),
        };
    }
    if let Expression::ParamLock { target, .. } = el
        && let Some(db_val) = crate::evaluator::decibels::decibel_literal(target)
        && let RuntimeValue::ParamLocked { mut params, .. } = val
    {
        params.insert(
            crate::evaluator::values::PARAM_DB_UNIT_TAG.to_string(),
            RuntimeValue::Bool(true),
        );
        return RuntimeValue::ParamLocked {
            base: alloc::boxed::Box::new(RuntimeValue::Number(db_val)),
            params,
        };
    }
    if let Some(time_unit) = array_time_unit_literal(el)
        && matches!(val, RuntimeValue::Number(_))
    {
        return RuntimeValue::ParamLocked {
            base: alloc::boxed::Box::new(val),
            params: HashMap::from([(
                PARAM_TIME_UNIT_TAG.to_string(),
                RuntimeValue::Str(time_unit.to_ascii_lowercase()),
            )]),
        };
    }
    val
}

/// Returns `true` when `el` is an inline `[...]` subdivision (or a `:dur`/parameter-locked
/// inline `[...]` subdivision like `[D3 E3 F3]:4` or `<C4 E4 G4>`), which must remain a
/// single step rather than being spliced flat into an enclosing pattern array.
#[must_use]
pub(crate) fn is_inline_subdivision_expr(el: &Expression) -> bool {
    match el {
        Expression::ArrayLiteral { .. } => true,
        Expression::ParamLock { target, .. } => is_inline_subdivision_expr(target),
        _ => false,
    }
}

#[must_use]
fn is_physical_seconds_step_duration_expr(expr: &Expression) -> bool {
    match expr {
        Expression::NumberLiteral { unit: Some(u), .. } => matches!(
            u.to_ascii_lowercase().as_str(),
            "ms" | "s" | "sec" | "secs" | "second" | "seconds"
        ),
        Expression::MemberAccess { property, .. } => matches!(
            property.to_ascii_lowercase().as_str(),
            "ms" | "s" | "sec" | "secs" | "second" | "seconds"
        ),
        _ => false,
    }
}

#[must_use]
fn is_rest_or_tie_value(item: &RuntimeValue) -> bool {
    match item {
        RuntimeValue::Number(n) => *n < 0.0 || n.is_sign_negative(),
        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
            matches!(s.trim(), "_" | "." | "-" | "~" | "" | "rest")
        }
        _ => false,
    }
}

fn merge_step_param_locks(
    inner_params: &mut HashMap<String, RuntimeValue>,
    outer_locks: &HashMap<String, RuntimeValue>,
) {
    for (k, v) in outer_locks {
        if matches!(k.as_str(), "velocity" | "vel" | "vol") {
            let outer_v = v.as_f64();
            let existing_v = inner_params
                .get("velocity")
                .or_else(|| inner_params.get("vel"))
                .or_else(|| inner_params.get("vol"))
                .map(RuntimeValue::as_f64);
            let combined = existing_v.map_or(outer_v, |iv| iv * outer_v);
            inner_params.remove("vel");
            inner_params.remove("vol");
            inner_params.insert("velocity".to_string(), RuntimeValue::Number(combined));
        } else if k == "gate" {
            let outer_g = v.as_f64();
            let existing_g = inner_params.get("gate").map(RuntimeValue::as_f64);
            let combined = existing_g.map_or(outer_g, |ig| ig * outer_g);
            inner_params.insert("gate".to_string(), RuntimeValue::Number(combined));
        } else {
            inner_params.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
}

#[must_use]
pub(crate) fn apply_param_locks_to_pattern_array(
    items: Vec<RuntimeValue>,
    outer_locks: &HashMap<String, RuntimeValue>,
) -> Vec<RuntimeValue> {
    if outer_locks.is_empty() {
        return items;
    }
    items
        .into_iter()
        .map(|item| {
            if is_rest_or_tie_value(&item) {
                return item;
            }
            match item {
                RuntimeValue::ParamLocked { base, mut params } => {
                    if is_rest_or_tie_value(&base) {
                        return RuntimeValue::ParamLocked { base, params };
                    }
                    merge_step_param_locks(&mut params, outer_locks);
                    RuntimeValue::ParamLocked { base, params }
                }
                RuntimeValue::Array(nested) if is_note_velocity_tuple(&nested) => {
                    let mut tuple = nested;
                    if let Some(v_lock) = outer_locks
                        .get("velocity")
                        .or_else(|| outer_locks.get("vel"))
                        .or_else(|| outer_locks.get("vol"))
                    {
                        tuple[1] = RuntimeValue::Number(tuple[1].as_f64() * v_lock.as_f64());
                    }
                    let mut non_vel = HashMap::new();
                    for (k, v) in outer_locks {
                        if !matches!(k.as_str(), "velocity" | "vel" | "vol") {
                            non_vel.insert(k.clone(), v.clone());
                        }
                    }
                    if non_vel.is_empty() {
                        RuntimeValue::Array(tuple)
                    } else {
                        RuntimeValue::ParamLocked {
                            base: alloc::boxed::Box::new(RuntimeValue::Array(tuple)),
                            params: non_vel,
                        }
                    }
                }
                RuntimeValue::Array(nested) => {
                    RuntimeValue::Array(apply_param_locks_to_pattern_array(nested, outer_locks))
                }
                other => {
                    let mut params = HashMap::new();
                    merge_step_param_locks(&mut params, outer_locks);
                    RuntimeValue::ParamLocked {
                        base: alloc::boxed::Box::new(other),
                        params,
                    }
                }
            }
        })
        .collect()
}

impl Evaluator {
    fn emit_choose_weight_error(&mut self, msg: String, loc: &crate::types::SourceLocation) {
        let line = loc.line.max(1);
        let col = loc.column.max(1);
        let dup = self
            .diagnostics
            .iter()
            .any(|d| d.line == line && d.column == col && d.message == msg);
        if !dup {
            self.diagnostics.push(crate::types::Diagnostic::new(
                msg,
                line,
                col,
                crate::types::constants::SEVERITY_ERROR,
            ));
        }
    }

    pub(crate) fn validate_choose_weights(
        &mut self,
        options_len: usize,
        ws: &[f64],
        loc: &crate::types::SourceLocation,
    ) {
        if ws.len() != options_len {
            self.emit_choose_weight_error(
                alloc::format!(
                    "choose() weights length ({}) must match choices length ({options_len}).",
                    ws.len()
                ),
                loc,
            );
        } else if ws.iter().any(|w| !w.is_finite() || *w < 0.0) {
            self.emit_choose_weight_error(
                String::from("choose() weights must be finite and >= 0.0."),
                loc,
            );
        } else if ws.iter().copied().sum::<f64>() <= 0.0 {
            self.emit_choose_weight_error(
                String::from("choose() weights must have a positive sum (> 0.0)."),
                loc,
            );
        }
    }

    pub(crate) fn resolve_choose_options_and_weights(
        &mut self,
        choices: &[Expression],
        weights: Option<&[Expression]>,
        loc: &crate::types::SourceLocation,
        env: &mut Environment,
    ) -> (Vec<RuntimeValue>, Option<Vec<f64>>) {
        if choices.is_empty() {
            return (Vec::new(), None);
        }
        if let Some(weight_exprs) = weights {
            let options: Vec<RuntimeValue> = choices
                .iter()
                .map(|c| self.eval_expression(c, env))
                .collect();
            let eval_weights: Vec<f64> = weight_exprs
                .iter()
                .map(|w| self.eval_expression(w, env).as_f64())
                .collect();
            self.validate_choose_weights(options.len(), &eval_weights, loc);
            return (options, Some(eval_weights));
        }
        if choices.len() == 1 && !matches!(choices[0], Expression::ArrayLiteral { .. }) {
            let options = match self.eval_expression(&choices[0], env) {
                RuntimeValue::Array(items) => items,
                single => vec![single],
            };
            return (options, None);
        }
        if choices.len() == 2 {
            let first = self.eval_expression(&choices[0], env);
            let second = self.eval_expression(&choices[1], env);
            if let (RuntimeValue::Array(items), RuntimeValue::Array(weight_vals)) =
                (&first, &second)
                && weight_vals
                    .iter()
                    .all(|v| matches!(v, RuntimeValue::Number(_)))
            {
                let ws: Vec<f64> = weight_vals.iter().map(RuntimeValue::as_f64).collect();
                self.validate_choose_weights(items.len(), &ws, loc);
                return (items.clone(), Some(ws));
            }
            return (vec![first, second], None);
        }
        let options = choices
            .iter()
            .map(|c| self.eval_expression(c, env))
            .collect();
        (options, None)
    }

    /// Evaluates a parameter value inside a step parameter lock (`C4(cutoff: choose(...))`),
    /// preserving per-trigger `Stochastic` and `RandRange` generators so each trigger re-rolls.
    pub(crate) fn eval_step_lock_param_expr(
        &mut self,
        k: &str,
        v: &Expression,
        is_node_override: bool,
        env: &mut Environment,
    ) -> RuntimeValue {
        let is_gain_lock = matches!(
            k.trim().to_ascii_lowercase().as_str(),
            "gain" | "vol" | "volume" | "level" | "amp"
        );
        if !is_node_override {
            match v {
                Expression::Choose {
                    choices,
                    weights,
                    loc,
                } => {
                    let (options, resolved_weights) = self.resolve_choose_options_and_weights(
                        choices,
                        weights.as_deref(),
                        loc,
                        env,
                    );
                    if options.is_empty() {
                        return RuntimeValue::Number(0.0);
                    }
                    let coerced_options = options
                        .into_iter()
                        .map(|opt| crate::evaluator::coerce_freq_param_value(k, Some(v), opt))
                        .collect();
                    return RuntimeValue::Stochastic {
                        options: coerced_options,
                        weights: resolved_weights,
                        probability: 1.0,
                    };
                }
                Expression::Rand { min, max, .. } => {
                    let min_db = crate::parser::literals::step_lock_db_literal(min);
                    let max_db = crate::parser::literals::step_lock_db_literal(max);
                    if is_gain_lock && (min_db.is_some() || max_db.is_some()) {
                        let lo_db =
                            min_db.unwrap_or_else(|| self.eval_expression(min, env).as_f64());
                        let hi_db =
                            max_db.unwrap_or_else(|| self.eval_expression(max, env).as_f64());
                        return RuntimeValue::RandRange {
                            min: lo_db,
                            max: hi_db,
                            db_to_linear: true,
                        };
                    }
                    let lo = crate::evaluator::coerce_freq_param_value(
                        k,
                        Some(min),
                        self.eval_expression(min, env),
                    )
                    .as_f64();
                    let hi = crate::evaluator::coerce_freq_param_value(
                        k,
                        Some(max),
                        self.eval_expression(max, env),
                    )
                    .as_f64();
                    return RuntimeValue::RandRange {
                        min: lo,
                        max: hi,
                        db_to_linear: false,
                    };
                }
                _ => {}
            }
        }
        crate::evaluator::coerce_freq_param_value(k, Some(v), self.eval_expression(v, env))
    }

    /// Builds a per-trigger [`RuntimeValue::Stochastic`] carrier from a `choose([...])` or
    /// probabilistic `?p` pattern element (SPEC §0.6). Candidate values are evaluated once here;
    /// the actual selection/gate is deferred to schedule time so each trigger can differ.
    pub(crate) fn stochastic_from_expr(
        &mut self,
        el: &Expression,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        match el {
            Expression::Choose {
                choices,
                weights,
                loc,
            } => {
                let (options, resolved_weights) =
                    self.resolve_choose_options_and_weights(choices, weights.as_deref(), loc, env);
                if options.is_empty() {
                    return None;
                }
                Some(RuntimeValue::Stochastic {
                    options,
                    weights: resolved_weights,
                    probability: 1.0,
                })
            }
            Expression::Probabilistic {
                expr, probability, ..
            } => {
                let inner = self.eval_expression(expr, env);
                Some(RuntimeValue::Stochastic {
                    options: vec![inner],
                    weights: None,
                    probability: *probability,
                })
            }
            _ => None,
        }
    }

    fn refresh_renamed_chain_tails_in_env(&self, env: &mut Environment) {
        if self.nodes.is_empty() {
            return;
        }
        let mut updates: Vec<(String, String)> = Vec::new();
        for k in self.nodes.keys() {
            if let Some(RuntimeValue::NodeRef(id)) = env.peek_without_read(k.as_str())
                && !self.nodes.contains_key(id.as_str())
            {
                let tail =
                    routing_graph::find_chain_tail(k.as_str(), &self.nodes, &self.connections);
                updates.push((k.clone(), tail));
            }
        }
        for (k, new_tail) in updates {
            env.set(k, RuntimeValue::NodeRef(new_tail));
        }
    }

    pub fn eval_expression(&mut self, expr: &Expression, env: &mut Environment) -> RuntimeValue {
        match expr {
            Expression::NumberLiteral { value, unit, .. } => {
                let mut num = *value;
                if let Some(u) = unit {
                    match u.as_str() {
                        "ms" => num /= 1000.0,
                        "khz" => num *= 1000.0,
                        "dotted" => num *= 1.5,
                        "triplet" => num *= 2.0 / 3.0,
                        "bar" | "bars" | "m" | "measures" => num *= self.beats_per_bar,
                        crate::parser::patterns::UNIT_BAR_SCALED_BEATS => {
                            num *= self.beats_per_bar
                                / crate::parser::patterns::DEFAULT_PATTERN_BAR_BEATS;
                        }
                        "octave" | "octaves" | "oct" => num *= 12.0,
                        "semitone" | "semitones" | "st" => num *= 1.0,
                        "cent" | "cents" => num /= 100.0,
                        // "bt"/"bts"/"beat"/"beats"/"bpm" and unknown units keep the raw beat value.
                        _ => {}
                    }
                }
                RuntimeValue::Number(num)
            }
            Expression::StringLiteral { value, .. } => RuntimeValue::Str(value.clone()),
            Expression::Sweep { to, .. } => {
                // A sweep used as a bare value (outside an automation call) resolves to its
                // target value. Automation method calls intercept the Sweep node earlier and
                // route it through the shared ramp scheduler (SPEC §0.4).
                self.eval_expression(to, env)
            }
            Expression::NoteLiteral { note, .. } => {
                if let Some(val) = env.get(note) {
                    return val.clone();
                }
                RuntimeValue::Str(note.clone())
            }
            Expression::RomanNumeral { numeral, .. } => {
                if let Some(val) = env.get(numeral) {
                    return val.clone();
                }
                RuntimeValue::Str(numeral.clone())
            }
            Expression::SymbolTag { tag, .. } => RuntimeValue::Str(tag.clone()),
            Expression::Identifier { name, .. } => {
                if name == "_" || name == "rest" {
                    return RuntimeValue::Number(-0.0);
                }
                if name.starts_with('_')
                    && name[1..].chars().all(|c| c.is_ascii_digit())
                    && let Ok(count) = name[1..].parse::<usize>()
                {
                    let rests = vec![RuntimeValue::Number(-0.0); count];
                    return RuntimeValue::Array(rests);
                }
                if let Some(val) = env.get(name) {
                    // A macro reference (SPEC §0.7) expands its stored, unevaluated body at the use
                    // site so stochastic transforms re-roll per use.
                    if let RuntimeValue::Macro { body } = val {
                        let body = body.clone();
                        return self.eval_macro_expansion(name, &body, env);
                    }
                    if let RuntimeValue::NodeRef(id) = val
                        && !self.nodes.contains_key(id)
                        && self.nodes.contains_key(name.as_str())
                    {
                        return RuntimeValue::NodeRef(routing_graph::find_chain_tail(
                            name.as_str(),
                            &self.nodes,
                            &self.connections,
                        ));
                    }
                    return val.clone();
                }
                if name.eq_ignore_ascii_case(crate::lexer::constants::KW_BPM) {
                    return RuntimeValue::Number(self.bpm);
                }
                if self.nodes.contains_key(name.as_str()) {
                    return RuntimeValue::NodeRef(name.to_string());
                }
                if parse_note(name).is_some() {
                    return RuntimeValue::Str(name.to_string());
                }
                RuntimeValue::Str(name.to_string())
            }
            Expression::MemberAccess {
                object,
                property,
                loc,
            } => {
                let prop_lower = property.to_ascii_lowercase();
                let obj = match self.resolve_device_path(object, env) {
                    Some(device_id) => RuntimeValue::NodeRef(device_id),
                    None => self.eval_expression(object, env),
                };
                if let RuntimeValue::Module(ref mod_env) = obj {
                    if let Some(val) = mod_env.get(property) {
                        match val {
                            RuntimeValue::Macro { body } => {
                                let body = body.clone();
                                return self.eval_macro_expansion(property, &body, env);
                            }
                            _ => return val.clone(),
                        }
                    }
                    self.diagnostics.push(crate::types::Diagnostic::new(
                        alloc::format!("Member '{property}' not found in module"),
                        loc.line,
                        loc.column,
                        crate::types::constants::SEVERITY_WARNING,
                    ));
                    return RuntimeValue::Str(property.clone());
                }
                if let Expression::Identifier { name, .. } = object.as_ref()
                    && name.starts_with('_')
                    && name[1..].chars().all(|c| c.is_ascii_digit())
                    && let Ok(count) = name[1..].parse::<usize>()
                {
                    match prop_lower.as_str() {
                        "bars" | "bar" => {
                            let mut rest_params = HashMap::new();
                            rest_params.insert(
                                "duration".to_string(),
                                RuntimeValue::Number((count as f64) * self.beats_per_bar),
                            );
                            return RuntimeValue::ParamLocked {
                                base: alloc::boxed::Box::new(RuntimeValue::Number(-0.0)),
                                params: rest_params,
                            };
                        }
                        "beats" | "beat" => {
                            let mut rest_params = HashMap::new();
                            rest_params
                                .insert("duration".to_string(), RuntimeValue::Number(count as f64));
                            return RuntimeValue::ParamLocked {
                                base: alloc::boxed::Box::new(RuntimeValue::Number(-0.0)),
                                params: rest_params,
                            };
                        }
                        _ => {}
                    }
                }
                if let RuntimeValue::Number(n) = obj {
                    match prop_lower.as_str() {
                        "beats" | "beat" | "bt" | "bpm" | "s" | "sec" | "secs" | "hz" | "st"
                        | "semitone" | "semitones" | "db" => return RuntimeValue::Number(n),
                        "bars" | "bar" => return RuntimeValue::Number(n * self.beats_per_bar),
                        "ms" => return RuntimeValue::Number(n / 1000.0),
                        "cents" | "cent" => return RuntimeValue::Number(n / 100.0),
                        "khz" => return RuntimeValue::Number(n * 1000.0),
                        "dotted" | "dot" => return RuntimeValue::Number(n * 1.5),
                        "triplet" | "trip" => return RuntimeValue::Number(n * 2.0 / 3.0),
                        "octave" | "octaves" | "oct" => return RuntimeValue::Number(n * 12.0),
                        "rev" | "reverse" => {
                            return RuntimeValue::SliceTransform {
                                index: n as usize,
                                pitch_shift: None,
                                reverse: true,
                                duration: None,
                                velocity: None,
                            };
                        }
                        _ => {}
                    }
                }
                if let RuntimeValue::SliceTransform {
                    index,
                    pitch_shift,
                    duration,
                    velocity,
                    ..
                } = obj
                    && (prop_lower == "rev" || prop_lower == "reverse")
                {
                    return RuntimeValue::SliceTransform {
                        index,
                        pitch_shift,
                        reverse: true,
                        duration,
                        velocity,
                    };
                }
                if (prop_lower == "rev" || prop_lower == "reverse")
                    && let RuntimeValue::ParamLocked { base, params } = &obj
                    && matches!(
                        base.as_ref(),
                        RuntimeValue::Number(_) | RuntimeValue::SliceTransform { .. }
                    )
                {
                    let rev_base = match base.as_ref() {
                        RuntimeValue::Number(n) => RuntimeValue::SliceTransform {
                            index: *n as usize,
                            pitch_shift: None,
                            reverse: true,
                            duration: None,
                            velocity: None,
                        },
                        RuntimeValue::SliceTransform {
                            index,
                            pitch_shift,
                            duration,
                            velocity,
                            ..
                        } => RuntimeValue::SliceTransform {
                            index: *index,
                            pitch_shift: *pitch_shift,
                            reverse: true,
                            duration: *duration,
                            velocity: *velocity,
                        },
                        other => other.clone(),
                    };
                    return RuntimeValue::ParamLocked {
                        base: alloc::boxed::Box::new(rev_base),
                        params: params.clone(),
                    };
                }
                if is_zero_arg_property_macro(&prop_lower) {
                    return self.eval_method_call(object, property, &[], None, env);
                }
                // Node properties (`fx.frequency`, `kick.pitch`, `keys.ladder.cutoff`) are
                // stage references or parameter targets; they must be resolved before the
                // note/number unit conversions below, which would otherwise turn `fx.frequency`
                // into a bare 440 and drop the cable.
                if let RuntimeValue::NodeRef(node_id) = obj {
                    if let Some(stage_id) = self.find_stage_in_chain(&node_id, property) {
                        return RuntimeValue::NodeRef(stage_id);
                    }
                    let resolved_id = self.resolve_member_param_node(object, &node_id, property);
                    return RuntimeValue::ParamTarget {
                        node_id: resolved_id,
                        param_name: property.clone(),
                    };
                }
                if let RuntimeValue::ParamTarget {
                    ref node_id,
                    param_name: ref sub_name,
                } = obj
                    && crate::audio_engine_bridge::drum_params::is_known_drum_voice(sub_name)
                {
                    let root_id = crate::evaluator::routing_graph::find_root_generator(
                        node_id,
                        &self.nodes,
                        &self.connections,
                    );
                    if self.is_drum_machine_node(&root_id)
                        && let Some(pad_param) =
                            crate::audio_engine_bridge::drum_params::resolve_drum_subpad_param(
                                sub_name, property,
                            )
                    {
                        return RuntimeValue::ParamTarget {
                            node_id: root_id,
                            param_name: pad_param,
                        };
                    }
                }
                if prop_lower == PARAM_HZ || prop_lower == "freq" || prop_lower == "frequency" {
                    let freq = match obj {
                        RuntimeValue::Number(n) => n,
                        RuntimeValue::Str(ref s) => parse_note(s).map_or(440.0, |n| n.freq),
                        _ => 440.0,
                    };
                    return RuntimeValue::Number(freq);
                }
                if prop_lower == PARAM_MIDI || prop_lower == "pitch" {
                    let midi = match obj {
                        RuntimeValue::Number(n) => n,
                        RuntimeValue::Str(ref s) => parse_note(s).map_or(69.0, |n| n.midi),
                        _ => 69.0,
                    };
                    return RuntimeValue::Number(midi);
                }
                if let RuntimeValue::Object(map) = obj
                    && let Some(v) = map.get(property)
                {
                    return v.clone();
                }
                RuntimeValue::Str(property.clone())
            }
            Expression::ArrayLiteral { elements, .. } => {
                self.eval_array_literal_with_context(elements, false, env)
            }
            Expression::ObjectLiteral { properties, .. } => {
                let mut map = HashMap::new();
                for (k, v) in properties {
                    map.insert(k.clone(), self.eval_expression(v, env));
                }
                RuntimeValue::Object(map)
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } => self.eval_binary_expression(operator, left, right, env),
            Expression::UnaryExpression {
                operator, argument, ..
            } => {
                if operator == "-" {
                    let is_inf_db = match argument.as_ref() {
                        Expression::Identifier { name, .. } => {
                            matches!(name.to_ascii_lowercase().as_str(), "inf" | "infdb")
                        }
                        Expression::MemberAccess {
                            object, property, ..
                        } => {
                            property.eq_ignore_ascii_case("db")
                                && matches!(
                                    object.as_ref(),
                                    Expression::Identifier { name, .. }
                                        if name.eq_ignore_ascii_case("inf")
                                )
                        }
                        _ => false,
                    };
                    if is_inf_db {
                        return RuntimeValue::Number(f64::from(
                            crate::automation_shape::DB_SILENCE_FLOOR,
                        ));
                    }
                }
                let base = self.eval_expression(argument, env);
                match operator.as_str() {
                    "-" => {
                        let arg = base.as_f64();
                        RuntimeValue::Number(-arg)
                    }
                    "!" => {
                        let mut params = HashMap::new();
                        params.insert("velocity".to_string(), RuntimeValue::Number(1.0));
                        params.insert("vel".to_string(), RuntimeValue::Number(1.0));
                        RuntimeValue::ParamLocked {
                            base: alloc::boxed::Box::new(base),
                            params,
                        }
                    }
                    "~" => {
                        let mut params = HashMap::new();
                        params.insert("velocity".to_string(), RuntimeValue::Number(0.35));
                        params.insert("vel".to_string(), RuntimeValue::Number(0.35));
                        RuntimeValue::ParamLocked {
                            base: alloc::boxed::Box::new(base),
                            params,
                        }
                    }
                    _ => base,
                }
            }
            Expression::FunctionCall {
                callee,
                args,
                named_args,
                loc,
            } => {
                self.current_call_loc = loc.clone();
                let res = self.eval_function_call(callee, args, named_args.as_ref(), env);
                self.refresh_renamed_chain_tails_in_env(env);
                res
            }
            Expression::MethodCall {
                object,
                method,
                args,
                named_args,
                loc,
            } => {
                self.current_call_loc = loc.clone();
                let ev_start = self.events.len();
                let has_exp_curve = self.current_section_duration.is_some()
                    && Self::method_sweep_has_explicit_curve(args, named_args.as_ref());
                let res = self.eval_method_call(object, method, args, named_args.as_ref(), env);
                if has_exp_curve {
                    self.mark_scheduled_automations_explicit_curve(ev_start);
                }
                if !matches!(
                    method.as_str(),
                    "play"
                        | "step"
                        | "melody"
                        | "notes"
                        | "riff"
                        | "arp"
                        | "chords"
                        | "euclid"
                        | "four"
                ) {
                    self.refresh_renamed_chain_tails_in_env(env);
                }
                res
            }
            Expression::Block { statements, .. } => {
                for stmt in statements {
                    self.eval_statement(stmt, env);
                }
                self.refresh_renamed_chain_tails_in_env(env);
                RuntimeValue::Bool(true)
            }
            Expression::Lambda { params, body, .. } => RuntimeValue::Lambda {
                params: params.clone(),
                body: body.clone(),
                env: env.capture_scope(),
            },
            Expression::Choose {
                choices,
                weights,
                loc,
            } => {
                let (options, resolved_weights) =
                    self.resolve_choose_options_and_weights(choices, weights.as_deref(), loc, env);
                if options.is_empty() {
                    RuntimeValue::Number(0.0)
                } else {
                    let idx = self
                        .rng
                        .sample_weighted_index(resolved_weights.as_deref(), options.len());
                    options[idx].clone()
                }
            }
            Expression::Rand { min, max, .. } => {
                let min_val = self.eval_expression(min, env).as_f64();
                let max_val = self.eval_expression(max, env).as_f64();
                let r = min_val + self.rng.next_f64() * (max_val - min_val);
                RuntimeValue::Number(r)
            }
            Expression::Probabilistic {
                expr, probability, ..
            } => {
                if self.rng.gen_bool(*probability) {
                    self.eval_expression(expr, env)
                } else {
                    RuntimeValue::Number(0.0)
                }
            }
            Expression::ParamLock { target, params, .. } => {
                let is_chord_step_lock = matches!(
                    target.as_ref(),
                    Expression::Identifier { name, .. }
                        if crate::theory::is_chord_symbol(name.as_str())
                            || crate::theory::parse_note(name.as_str()).is_some()
                            || crate::theory::is_harmony_chord_token(name.as_str())
                ) && (params.contains_key("duration")
                    || params.contains_key("dur")
                    || params.contains_key("velocity")
                    || params.contains_key("vel")
                    || params.contains_key("hold")
                    || params.contains_key("gate")
                    || params.contains_key("strum")
                    || params.contains_key("spread")
                    || params.contains_key("condition")
                    || params.contains_key("cond"));
                if !is_chord_step_lock
                    && let Expression::Identifier { name, .. } = target.as_ref()
                    && env.get(name).is_none()
                    && crate::audio_engine_bridge::is_known_audio_module(name)
                {
                    let name_lower = name.to_ascii_lowercase();
                    return self.eval_builtin_fallback(name, &name_lower, &[], Some(params), env);
                }
                if params.len() == 1
                    && let Some(hold_expr) = params.get("hold")
                {
                    return RuntimeValue::Array(self.eval_hold_param_lock(target, hold_expr, env));
                }
                let mut obj = if params.contains_key("polyrhythm_layers")
                    && let Expression::ArrayLiteral {
                        elements: layer_exprs,
                        ..
                    } = target.as_ref()
                {
                    RuntimeValue::Array(
                        layer_exprs
                            .iter()
                            .map(|le| self.eval_seq_pattern_expr(le, env))
                            .collect(),
                    )
                } else {
                    self.eval_expression(target, env)
                };
                if self.pattern_array_depth > 0
                    && let Expression::Identifier {
                        name: ident_name, ..
                    } = target.as_ref()
                    && matches!(obj, RuntimeValue::NodeRef(_))
                {
                    obj = RuntimeValue::Str(ident_name.to_string());
                }
                let is_node_override =
                    self.pattern_array_depth == 0 && matches!(obj, RuntimeValue::NodeRef(_));
                let has_step_span = params.contains_key(crate::parser::patterns::PARAM_STEP_SPAN);
                let mut evaluated_params = HashMap::new();
                for (k, v) in params {
                    let mut val = self.eval_step_lock_param_expr(k, v, is_node_override, env);
                    if !is_node_override
                        && !has_step_span
                        && matches!(k.as_str(), "duration" | "dur")
                        && is_physical_seconds_step_duration_expr(v)
                    {
                        const SECONDS_PER_MINUTE: f64 = 60.0;
                        const FALLBACK_BPM: f64 = 120.0;
                        let active_bpm = if self.bpm > 0.0 {
                            self.bpm
                        } else {
                            FALLBACK_BPM
                        };
                        let secs = val.as_f64();
                        val = RuntimeValue::Number(secs * (active_bpm / SECONDS_PER_MINUTE));
                    }
                    if matches!(k.to_ascii_lowercase().as_str(), "pitch" | "tune") {
                        match crate::evaluator::positional_args::classify_drum_pitch_expr_unit(v) {
                            crate::evaluator::positional_args::DrumPitchExprUnit::Semitones => {
                                evaluated_params.insert(
                                    "__drum_pitch_unit".to_string(),
                                    RuntimeValue::Str("st".to_string()),
                                );
                            }
                            crate::evaluator::positional_args::DrumPitchExprUnit::Hz => {
                                evaluated_params.insert(
                                    "__drum_pitch_unit".to_string(),
                                    RuntimeValue::Str("hz".to_string()),
                                );
                            }
                            crate::evaluator::positional_args::DrumPitchExprUnit::None => {}
                        }
                    }
                    evaluated_params.insert(k.clone(), val);
                }
                if is_node_override
                    && let RuntimeValue::NodeRef(ref node_id) = obj
                    && let Some(node) = self.nodes.get_mut(node_id)
                {
                    let canonical =
                        crate::audio_engine_bridge::resolve_canonical_module(&node.module_type);
                    for (k, v) in &evaluated_params {
                        if k == "__drum_pitch_unit" {
                            continue;
                        }
                        let mut stored = v.clone();
                        if canonical == crate::types::constants::MODULE_DRUM_MACHINE
                            && matches!(k.to_ascii_lowercase().as_str(), "pitch" | "tune")
                            && let Some(orig_expr) = params.get(k)
                        {
                            stored = crate::evaluator::positional_args::apply_drum_pitch_unit_hint(
                                &canonical,
                                &k.to_ascii_lowercase(),
                                orig_expr,
                                stored,
                                &mut node.params,
                            );
                        }
                        node.params.insert(k.clone(), stored.to_json_val());
                    }
                }
                let keep_array_wrapped = evaluated_params.contains_key("chord_cluster")
                    || evaluated_params.contains_key("polyrhythm_layers")
                    || evaluated_params.contains_key("step_dur")
                    || (is_inline_subdivision_expr(target)
                        && (evaluated_params.contains_key("duration")
                            || evaluated_params.contains_key("dur")
                            || evaluated_params.contains_key("condition")
                            || evaluated_params.contains_key("cond")));
                if !keep_array_wrapped && let RuntimeValue::Array(sub_arr) = obj {
                    return RuntimeValue::Array(apply_param_locks_to_pattern_array(
                        sub_arr,
                        &evaluated_params,
                    ));
                }
                if let RuntimeValue::ParamLocked {
                    base: inner_base,
                    params: mut inner_params,
                } = obj
                {
                    inner_params.extend(evaluated_params);
                    return RuntimeValue::ParamLocked {
                        base: inner_base,
                        params: inner_params,
                    };
                }
                RuntimeValue::ParamLocked {
                    base: alloc::boxed::Box::new(obj),
                    params: evaluated_params,
                }
            }
            Expression::SliceTransform {
                index,
                pitch_shift,
                reverse,
                duration,
                velocity,
                ..
            } => RuntimeValue::SliceTransform {
                index: *index,
                pitch_shift: *pitch_shift,
                reverse: *reverse,
                duration: *duration,
                velocity: *velocity,
            },
        }
    }
}

mod binary_and_calls;
pub(crate) mod builtins_and_assertions;
mod pattern_steps;
pub(crate) mod section_morph;
pub(crate) mod sections_and_instantiation;
pub(crate) mod song_evaluation;
pub(crate) mod song_overlap;
pub(crate) mod song_param_query;
pub(crate) mod voice_and_resample;
