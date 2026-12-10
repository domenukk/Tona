//! Pattern array and chord transformation methods (`filter`, `map`, `inv`, `drop2`, `voice_lead`,
//! `quantize`, `stack`, `swing`, `strum`, `humanize`, `vel`, `gate`, `cutoff`, `sometimes`).

use alloc::{
    string::{String, ToString},
    vec,
    vec::Vec,
};

use hashbrown::HashMap;

use crate::{
    evaluator::{
        Evaluator,
        constants::{DEFAULT_VELOCITY, KW_FILTER, PARAM_VELOCITY},
        theory_melody,
        values::{Environment, RuntimeValue},
    },
    types::Expression,
};

/// Maximum swing nudge in beats applied to odd 16th-note steps at `swing == 1.0`
/// (`SPEC.md` §4: `swing * 2/3` of a step = `0.25 * (2.0 / 3.0)` beats).
const SWING_MAX_NUDGE_BEATS: f64 =
    theory_melody::pattern_transforms::SPEC_SWING_SIXTEENTH_MAX_BEATS;

/// Extracts a MIDI pitch from a pattern value (numeric MIDI or a parseable note/chord token).
/// Returns `None` for rests, glyphs, and other non-pitch values.
fn value_to_midi(v: &RuntimeValue) -> Option<f64> {
    match v {
        RuntimeValue::Number(m) if *m > 0.0 => Some(*m),
        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
            crate::theory::parse_note(s).map(|info| info.midi)
        }
        _ => None,
    }
}

#[must_use]
fn unwrap_filter_subject(item: &RuntimeValue) -> RuntimeValue {
    match item {
        RuntimeValue::ParamLocked { base, .. } => unwrap_filter_subject(base),
        other => other.clone(),
    }
}

#[must_use]
fn is_recognized_scale_name(clean_lower: &str) -> bool {
    crate::lens::values::SUPPORTED_SCALES.contains(&clean_lower)
        || matches!(clean_lower, "aeolian" | "ionian")
}

#[must_use]
fn step_item_nominal_velocity(v: &RuntimeValue) -> Option<f64> {
    if theory_melody::pattern_transforms::is_rest_or_tie_item(v) {
        return None;
    }
    match v {
        RuntimeValue::ParamLocked { base, params } => {
            if let Some(vel) = params
                .get(PARAM_VELOCITY)
                .or_else(|| params.get("vel"))
                .or_else(|| params.get("vol"))
            {
                Some(vel.as_f64())
            } else {
                step_item_nominal_velocity(base)
            }
        }
        RuntimeValue::SliceTransform { velocity, .. } => Some(velocity.unwrap_or(DEFAULT_VELOCITY)),
        RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
            let trimmed = s.trim();
            if theory_melody::pattern_transforms::is_rest_or_tie_str(trimmed) {
                None
            } else if let Some(gv) = crate::evaluator::constants::glyph_velocity(trimmed) {
                Some(gv)
            } else {
                Some(DEFAULT_VELOCITY)
            }
        }
        RuntimeValue::Bool(false) => None,
        _ => Some(DEFAULT_VELOCITY),
    }
}

#[must_use]
fn with_step_velocity_lock(item: &RuntimeValue, new_vel: f64) -> RuntimeValue {
    match item {
        RuntimeValue::ParamLocked { base, params } => {
            let mut p = params.clone();
            p.insert(PARAM_VELOCITY.to_string(), RuntimeValue::Number(new_vel));
            p.remove("vel");
            RuntimeValue::ParamLocked {
                base: base.clone(),
                params: p,
            }
        }
        other => {
            let mut p = HashMap::new();
            p.insert(PARAM_VELOCITY.to_string(), RuntimeValue::Number(new_vel));
            RuntimeValue::ParamLocked {
                base: alloc::boxed::Box::new(other.clone()),
                params: p,
            }
        }
    }
}

/// Floating-point tolerance when checking that a runtime numeric array index is an integer.
const INDEX_INT_TOL: f64 = 1.0e-9;

impl Evaluator {
    pub(crate) fn eval_array_index_postfix(
        &mut self,
        obj: &RuntimeValue,
        obj_loc: &crate::types::SourceLocation,
        call_loc: &crate::types::SourceLocation,
        args: &[Expression],
        env: &mut Environment,
    ) -> RuntimeValue {
        let loc = if call_loc.line > 0 { call_loc } else { obj_loc };
        let RuntimeValue::Array(items) = obj else {
            self.emit_strict_diag(
                "Cannot index non-array value.".to_string(),
                loc.line,
                loc.column,
                crate::types::constants::SEVERITY_ERROR,
                None,
                None,
            );
            return RuntimeValue::Number(0.0);
        };
        let Some(idx_expr) = args.first() else {
            self.emit_strict_diag(
                "Missing index expression in array indexing.".to_string(),
                loc.line,
                loc.column,
                crate::types::constants::SEVERITY_ERROR,
                None,
                None,
            );
            return RuntimeValue::Number(0.0);
        };
        let idx_val = self.eval_expression(idx_expr, env);
        let idx_loc = idx_expr.location();
        let diag_loc = if idx_loc.line > 0 { idx_loc } else { loc };
        let RuntimeValue::Number(raw_idx) = idx_val else {
            self.emit_strict_diag(
                alloc::format!(
                    "Array index '{}' must be a non-negative integer.",
                    idx_val.as_str()
                ),
                diag_loc.line,
                diag_loc.column,
                crate::types::constants::SEVERITY_ERROR,
                None,
                None,
            );
            return RuntimeValue::Number(0.0);
        };
        if !raw_idx.is_finite() || (raw_idx - raw_idx.trunc()).abs() > INDEX_INT_TOL {
            self.emit_strict_diag(
                alloc::format!(
                    "Array index {raw_idx} out of bounds for array of length {} (index must be an integer).",
                    items.len()
                ),
                diag_loc.line,
                diag_loc.column,
                crate::types::constants::SEVERITY_ERROR,
                None,
                None,
            );
            return RuntimeValue::Number(0.0);
        }
        let idx_i64 = raw_idx.trunc() as i64;
        if idx_i64 < 0 || (idx_i64 as usize) >= items.len() {
            self.emit_strict_diag(
                alloc::format!(
                    "Array index {idx_i64} out of bounds for array of length {}.",
                    items.len()
                ),
                diag_loc.line,
                diag_loc.column,
                crate::types::constants::SEVERITY_ERROR,
                None,
                None,
            );
            return RuntimeValue::Number(0.0);
        }
        items[idx_i64 as usize].clone()
    }

    /// Handles method calls on array values (and single-step chord/note scalars):
    /// `filter`, `map`, `map_velocity`, `sometimes`/`often`/`rarely`, chord voicing transforms
    /// (`inv`, `drop2`, `voice_lead`), and context-aware pattern transformations.
    pub(crate) fn eval_array_method_call(
        &mut self,
        arr: &[RuntimeValue],
        method_lower: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        // Track N.3: When `.inv(n)` or `.drop2()` is called on a single chord symbol (e.g.
        // `Dm9.inv(1)` or `Cmaj7.drop2()`), expand the chord symbol into its constituent MIDI
        // notes in the active key/scale before applying the voicing transform.
        let expanded_chord_notes: Option<Vec<RuntimeValue>> =
            if arr.len() == 1 && matches!(method_lower, "inv" | "drop2") {
                match &arr[0] {
                    RuntimeValue::Str(s) | RuntimeValue::NodeRef(s)
                        if crate::theory::parse_note(s.trim()).is_none()
                            && crate::theory::is_chord_symbol(s.trim()) =>
                    {
                        let notes =
                            crate::theory::resolve_chord_notes(s.trim(), &self.root, &self.scale);
                        if notes.len() >= 2 {
                            Some(notes.into_iter().map(RuntimeValue::Number).collect())
                        } else {
                            None
                        }
                    }
                    _ => None,
                }
            } else {
                None
            };
        let effective_arr: &[RuntimeValue] = expanded_chord_notes.as_deref().unwrap_or(arr);

        if method_lower == KW_FILTER {
            if let Some(first) = args.first() {
                let lambda_val = self.eval_expression(first, env);
                if let RuntimeValue::Lambda {
                    params,
                    body,
                    env: lambda_env,
                } = lambda_val
                {
                    let mut filtered = Vec::with_capacity(effective_arr.len());
                    let mut local_env = lambda_env.child_scope_with_capacity(params.len());
                    for (i, item) in effective_arr.iter().enumerate() {
                        if theory_melody::pattern_transforms::is_rest_or_tie_item(item) {
                            filtered.push(item.clone());
                            continue;
                        }
                        local_env.reset_child_scope(&lambda_env, params.len());
                        if let Some(p) = params.first() {
                            local_env.set(p.clone(), unwrap_filter_subject(item));
                        }
                        if let Some(p2) = params.get(1) {
                            local_env.set(p2.clone(), RuntimeValue::Number(i as f64));
                        }
                        let res = self.eval_expression(&body, &mut local_env);
                        if res.is_truthy() {
                            filtered.push(item.clone());
                        } else {
                            filtered.push(
                                theory_melody::pattern_transforms::make_rest_preserving_timing(
                                    item,
                                ),
                            );
                        }
                    }
                    return Some(RuntimeValue::Array(filtered));
                }
            }
        } else if method_lower == "map" {
            if let Some(first) = args.first() {
                let lambda_val = self.eval_expression(first, env);
                if let RuntimeValue::Lambda {
                    params,
                    body,
                    env: lambda_env,
                } = lambda_val
                {
                    let mut mapped = Vec::with_capacity(effective_arr.len());
                    let mut local_env = lambda_env.child_scope_with_capacity(params.len());
                    for (i, item) in effective_arr.iter().enumerate() {
                        if theory_melody::pattern_transforms::is_rest_or_tie_item(item) {
                            mapped.push(item.clone());
                            continue;
                        }
                        local_env.reset_child_scope(&lambda_env, params.len());
                        if let Some(p) = params.first() {
                            local_env.set(p.clone(), item.clone());
                        }
                        if let Some(p2) = params.get(1) {
                            local_env.set(p2.clone(), RuntimeValue::Number(i as f64));
                        }
                        let res = self.eval_expression(&body, &mut local_env);
                        mapped.push(res);
                    }
                    return Some(RuntimeValue::Array(mapped));
                }
            }
        } else if method_lower == "map_velocity" {
            if let Some(first) = args.first() {
                let lambda_val = self.eval_expression(first, env);
                if let RuntimeValue::Lambda {
                    params,
                    body,
                    env: lambda_env,
                } = lambda_val
                {
                    let mut mapped = Vec::with_capacity(effective_arr.len());
                    let mut local_env = lambda_env.child_scope_with_capacity(params.len());
                    for (i, item) in effective_arr.iter().enumerate() {
                        let Some(cur_vel) = step_item_nominal_velocity(item) else {
                            mapped.push(item.clone());
                            continue;
                        };
                        local_env.reset_child_scope(&lambda_env, params.len());
                        if params.len() >= 2 {
                            local_env.set(params[0].clone(), RuntimeValue::Number(i as f64));
                            local_env.set(params[1].clone(), RuntimeValue::Number(cur_vel));
                        } else if let Some(p) = params.first() {
                            local_env.set(p.clone(), RuntimeValue::Number(cur_vel));
                        }
                        let raw_vel = self.eval_expression(&body, &mut local_env).as_f64();
                        let clamped = if raw_vel.is_finite() {
                            raw_vel.clamp(0.0, 1.0)
                        } else {
                            cur_vel.clamp(0.0, 1.0)
                        };
                        mapped.push(with_step_velocity_lock(item, clamped));
                    }
                    return Some(RuntimeValue::Array(mapped));
                }
            }
        } else if method_lower == "every" {
            return Some(self.eval_every_array_method(effective_arr, args, named_args, env));
        } else if matches!(method_lower, "sometimes" | "often" | "rarely") {
            // The lambda forms are handled here; a bare probability (`riff.sometimes(0.3)`,
            // `riff.often()`) is the per-step form implemented with the other transforms below.
            if let Some(res) =
                self.eval_probabilistic_array_method(effective_arr, method_lower, args, env)
            {
                return Some(res);
            }
        } else if let Some(res) =
            self.eval_context_array_transform(effective_arr, method_lower, args, named_args, env)
        {
            return Some(res);
        }

        let mut rng = self.rng.clone();
        let res = theory_melody::eval_array_transform(
            effective_arr,
            method_lower,
            args,
            &mut rng,
            &mut |e| self.eval_expression(e, env),
        );
        if let Some(r) = res {
            self.rng = rng;
            // When `.inv(n)` or `.drop2()` expanded a single chord symbol into its notes, wrap it
            // as a `chord_cluster` so `.play([Dm9.inv(1), G7.inv(2)])` triggers all voices of the
            // inverted chord simultaneously rather than subdividing them across the step!
            if expanded_chord_notes.is_some()
                && let RuntimeValue::Array(chord_notes) = r
            {
                let mut p_map = HashMap::new();
                p_map.insert("chord_cluster".to_string(), RuntimeValue::Number(1.0));
                return Some(RuntimeValue::ParamLocked {
                    base: alloc::boxed::Box::new(RuntimeValue::Array(chord_notes)),
                    params: p_map,
                });
            }
            return Some(r);
        }
        None
    }

    /// Canonical array transforms that need evaluator context or produce polyphony/timing.
    fn eval_context_array_transform(
        &mut self,
        arr: &[RuntimeValue],
        method_lower: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        match method_lower {
            "harmonize" => {
                let (intervals, root_override, scale_override) =
                    theory_melody::parse_harmonize_intervals(
                        args,
                        named_args,
                        env,
                        &mut |e, env| self.eval_expression(e, env),
                    );
                let root = root_override.unwrap_or_else(|| self.root.clone());
                let scale = scale_override.unwrap_or_else(|| self.scale.clone());
                let harmonized = theory_melody::harmonize_array(arr, &intervals, &root, &scale);
                Some(RuntimeValue::Array(harmonized))
            }
            "humanize" => {
                let (timing_beats, vel_spread) = self.parse_humanize_args(args, named_args, env);
                let mut g_rng =
                    theory_melody::pattern_transforms::gaussian_rng_from_eval_rng(&mut self.rng);
                let out = theory_melody::humanize_array(arr, timing_beats, vel_spread, &mut g_rng);
                Some(RuntimeValue::Array(out))
            }
            "drunk" => {
                let step_expr = named_args
                    .and_then(|n| n.get("step").or_else(|| n.get("steps")))
                    .or_else(|| args.first());
                let max_step = step_expr.map_or(2, |e| {
                    self.eval_expression(e, env).as_f64().round().max(0.0) as i32
                });
                let root = self.root.clone();
                let scale = self.scale.clone();
                let out = theory_melody::pattern_transforms::drunk_pattern(
                    arr,
                    max_step,
                    &root,
                    &scale,
                    &mut self.rng,
                );
                Some(RuntimeValue::Array(out))
            }
            "mutate" => {
                let prob_expr = named_args
                    .and_then(|n| {
                        n.get("prob")
                            .or_else(|| n.get("probability"))
                            .or_else(|| n.get("chance"))
                    })
                    .or_else(|| args.first());
                let prob = prob_expr.map_or(0.3, |e| {
                    self.eval_expression(e, env).as_f64().clamp(0.0, 1.0)
                });
                let root = self.root.clone();
                let scale = self.scale.clone();
                let out = theory_melody::pattern_transforms::mutate_pattern(
                    arr,
                    prob,
                    &root,
                    &scale,
                    &mut self.rng,
                );
                Some(RuntimeValue::Array(out))
            }
            "quantize" => {
                let arg_expr = named_args
                    .and_then(|n| n.get("scale").or_else(|| n.get("mode")))
                    .or_else(|| args.first());
                let scale = match arg_expr
                    .map(|a| (a.location().clone(), self.eval_expression(a, env)))
                {
                    Some((arg_loc, RuntimeValue::Str(s) | RuntimeValue::NodeRef(s))) => {
                        let trimmed = s.trim();
                        let clean = trimmed.trim_start_matches(['#', ':']).to_ascii_lowercase();
                        if clean.is_empty() || clean == "scale" {
                            self.scale.clone()
                        } else if is_recognized_scale_name(&clean) {
                            clean
                        } else {
                            let loc = if arg_loc.line > 0 {
                                arg_loc
                            } else {
                                self.current_call_loc.clone()
                            };
                            let sug = Self::find_closest_scale_suggestion(&clean);
                            self.emit_strict_diag(
                                alloc::format!(
                                    "Unknown scale '{trimmed}' in `.quantize(...)`; did you mean '#{sug}' or '#scale'?"
                                ),
                                loc.line.max(1),
                                loc.column.max(1),
                                crate::types::constants::SEVERITY_ERROR,
                                Some(alloc::format!("#{sug}")),
                                None,
                            );
                            self.scale.clone()
                        }
                    }
                    _ => self.scale.clone(),
                };
                let root = self.root.clone();
                let out = theory_melody::pattern_transforms::quantize_pattern(arr, &root, &scale);
                Some(RuntimeValue::Array(out))
            }
            "detune" => {
                let cents = args
                    .first()
                    .map_or(0.0, |a| self.eval_expression(a, env).as_f64());
                let semis = cents / 100.0;
                let out = arr
                    .iter()
                    .map(|item| {
                        value_to_midi(item)
                            .map_or_else(|| item.clone(), |m| RuntimeValue::Number(m + semis))
                    })
                    .collect();
                Some(RuntimeValue::Array(out))
            }
            "stack" => {
                let other = args.first().map(|a| self.eval_expression(a, env));
                let Some(other_val) = other else {
                    return Some(RuntimeValue::Array(arr.to_vec()));
                };
                if matches!(&other_val, RuntimeValue::Array(v) if v.is_empty()) {
                    return Some(RuntimeValue::Array(arr.to_vec()));
                }
                Some(theory_melody::pattern_transforms::build_parallel_pattern(
                    vec![RuntimeValue::Array(arr.to_vec()), other_val],
                ))
            }
            "swing" => {
                let amt = args
                    .first()
                    .or_else(|| named_args.and_then(|n| n.get("amount").or_else(|| n.get("swing"))))
                    .map_or(0.0, |a| self.eval_expression(a, env).as_f64());
                let base_step = arr
                    .first()
                    .and_then(|it| match it {
                        RuntimeValue::ParamLocked { params, .. } => {
                            params.get("step_dur").map(RuntimeValue::as_f64)
                        }
                        _ => None,
                    })
                    .unwrap_or(crate::parser::patterns::DEFAULT_SIXTEENTH_STEP_BEATS);
                let nudge = if (base_step - crate::parser::patterns::DEFAULT_SIXTEENTH_STEP_BEATS)
                    .abs()
                    < 1.0e-9
                {
                    amt.clamp(0.0, 1.0) * SWING_MAX_NUDGE_BEATS
                } else {
                    amt.clamp(0.0, 1.0) * base_step * theory_melody::SWING_TRIPLET_RATIO
                };
                let out = arr
                    .iter()
                    .enumerate()
                    .map(|(i, item)| {
                        let (base_val, mut p) = match item {
                            RuntimeValue::ParamLocked { base, params } => {
                                ((**base).clone(), params.clone())
                            }
                            other => (other.clone(), HashMap::new()),
                        };
                        p.insert("swing_override".to_string(), RuntimeValue::Number(0.0));
                        if i % 2 == 1 && nudge > 0.0 {
                            p.insert("nudge".to_string(), RuntimeValue::Number(nudge));
                        }
                        RuntimeValue::ParamLocked {
                            base: alloc::boxed::Box::new(base_val),
                            params: p,
                        }
                    })
                    .collect();
                Some(RuntimeValue::Array(out))
            }
            "strum" | "harp" => {
                let is_harp = method_lower == "harp";
                let default_secs = if is_harp { 0.024 } else { 0.018 };
                let default_oct = if is_harp { 3.0 } else { 1.0 };
                let current_bpm = self.bpm;
                let spread_beats = args
                    .first()
                    .or_else(|| named_args.and_then(|n| n.get("spread").or_else(|| n.get("strum"))))
                    .map_or(default_secs * (current_bpm / 60.0), |a| {
                        self.eval_timing_expr_to_beats(a, env).max(0.0)
                    });
                let octaves = named_args
                    .and_then(|n| n.get("octaves").or_else(|| n.get("oct")))
                    .map_or(default_oct, |e| {
                        self.eval_expression(e, env).as_f64().clamp(1.0, 3.0)
                    });
                let direction = named_args
                    .and_then(|n| {
                        n.get("direction")
                            .or_else(|| n.get("dir"))
                            .or_else(|| n.get("mode"))
                    })
                    .map(|e| self.eval_expression(e, env).as_str());
                let out = arr
                    .iter()
                    .map(|item| {
                        let (base, mut p) = match item {
                            RuntimeValue::ParamLocked { base, params } => {
                                (base.clone(), params.clone())
                            }
                            other => (alloc::boxed::Box::new(other.clone()), HashMap::new()),
                        };
                        p.insert("strum".to_string(), RuntimeValue::Number(spread_beats));
                        if octaves > 1.0 {
                            p.insert("strum_octaves".to_string(), RuntimeValue::Number(octaves));
                        }
                        if let Some(ref dir) = direction {
                            p.insert(
                                "strum_direction".to_string(),
                                RuntimeValue::Str(dir.clone()),
                            );
                        }
                        RuntimeValue::ParamLocked { base, params: p }
                    })
                    .collect();
                Some(RuntimeValue::Array(out))
            }
            "voicing" => {
                let (from_v, to_v) = match args.first() {
                    Some(Expression::Sweep { from, to, .. }) => (
                        self.eval_expression(from, env).as_f64().clamp(-1.0, 1.0),
                        self.eval_expression(to, env).as_f64().clamp(-1.0, 1.0),
                    ),
                    Some(e) => {
                        let v = self.eval_expression(e, env).as_f64().clamp(-1.0, 1.0);
                        (v, v)
                    }
                    None => (0.0, 0.0),
                };
                let denom = (arr.len().saturating_sub(1)).max(1) as f64;
                let out = arr
                    .iter()
                    .enumerate()
                    .map(|(i, item)| {
                        let v = from_v + (to_v - from_v) * ((i as f64) / denom);
                        let (base, mut p) = match item {
                            RuntimeValue::ParamLocked { base, params } => {
                                (base.clone(), params.clone())
                            }
                            other => (alloc::boxed::Box::new(other.clone()), HashMap::new()),
                        };
                        p.insert("voicing".to_string(), RuntimeValue::Number(v));
                        RuntimeValue::ParamLocked { base, params: p }
                    })
                    .collect();
                Some(RuntimeValue::Array(out))
            }
            "slop" => {
                let max_slop_beats = 0.060 * (self.bpm / 60.0);
                let slop_beats = args
                    .first()
                    .or_else(|| named_args.and_then(|n| n.get("slop").or_else(|| n.get("amount"))))
                    .map_or(0.018 * (self.bpm / 60.0), |a| {
                        self.eval_timing_expr_to_beats(a, env)
                            .clamp(0.0, max_slop_beats)
                    });
                let out = arr
                    .iter()
                    .map(|item| {
                        let (base, mut p) = match item {
                            RuntimeValue::ParamLocked { base, params } => {
                                (base.clone(), params.clone())
                            }
                            other => (alloc::boxed::Box::new(other.clone()), HashMap::new()),
                        };
                        p.insert("slop".to_string(), RuntimeValue::Number(slop_beats));
                        RuntimeValue::ParamLocked { base, params: p }
                    })
                    .collect();
                Some(RuntimeValue::Array(out))
            }
            "dynamics" => {
                let min_v = named_args
                    .and_then(|n| n.get("min").or_else(|| n.get("from")))
                    .or_else(|| args.first())
                    .map_or(0.5, |e| self.eval_expression(e, env).as_f64());
                let max_v = named_args
                    .and_then(|n| n.get("max").or_else(|| n.get("to")))
                    .or_else(|| args.get(1))
                    .map_or(0.9, |e| self.eval_expression(e, env).as_f64());
                let span = (max_v - min_v).abs();
                let base_v = min_v.min(max_v);
                let out = arr
                    .iter()
                    .map(|item| {
                        let Some(nom_vel) = step_item_nominal_velocity(item) else {
                            return item.clone();
                        };
                        let new_vel = crate::evaluator::velocity_overshoot::clamp_note_velocity(
                            base_v + nom_vel.clamp(0.0, 1.0) * span,
                        );
                        with_step_velocity_lock(item, new_vel)
                    })
                    .collect();
                Some(RuntimeValue::Array(out))
            }
            "nudge" => {
                let offset_beats = args
                    .first()
                    .or_else(|| named_args.and_then(|n| n.get("offset").or_else(|| n.get("time"))))
                    .map_or(0.0, |a| self.eval_timing_expr_to_beats(a, env));
                let out = arr
                    .iter()
                    .map(|item| {
                        if step_item_nominal_velocity(item).is_none() {
                            return item.clone();
                        }
                        match item {
                            RuntimeValue::ParamLocked { base, params } => {
                                let mut p = params.clone();
                                let prev = p.get("nudge").map_or(0.0, RuntimeValue::as_f64);
                                p.insert(
                                    "nudge".to_string(),
                                    RuntimeValue::Number(prev + offset_beats),
                                );
                                RuntimeValue::ParamLocked {
                                    base: base.clone(),
                                    params: p,
                                }
                            }
                            other => {
                                let mut p = HashMap::new();
                                p.insert("nudge".to_string(), RuntimeValue::Number(offset_beats));
                                RuntimeValue::ParamLocked {
                                    base: alloc::boxed::Box::new(other.clone()),
                                    params: p,
                                }
                            }
                        }
                    })
                    .collect();
                Some(RuntimeValue::Array(out))
            }
            "accent" => {
                if let Some(first) = args.first()
                    && let RuntimeValue::Array(v_arr) = self.eval_expression(first, env)
                {
                    let vals: Vec<f64> = v_arr.iter().map(|v| v.as_f64().clamp(0.0, 2.0)).collect();
                    return Some(RuntimeValue::Array(theory_melody::apply_step_articulation(
                        arr,
                        None,
                        Some(&vals),
                        None,
                    )));
                }
                let every_n = named_args
                    .and_then(|n| n.get("every"))
                    .or_else(|| args.first())
                    .map_or(4usize, |e| {
                        self.eval_expression(e, env).as_f64().max(1.0) as usize
                    });
                let boost = named_args
                    .and_then(|n| {
                        n.get("boost")
                            .or_else(|| n.get("amt"))
                            .or_else(|| n.get("amount"))
                    })
                    .or_else(|| args.get(1))
                    .map_or(1.3, |e| self.eval_expression(e, env).as_f64());
                let mut hit_idx = 0usize;
                let out = arr
                    .iter()
                    .map(|item| {
                        let Some(nom_vel) = step_item_nominal_velocity(item) else {
                            return item.clone();
                        };
                        let current_hit = hit_idx;
                        hit_idx += 1;
                        if every_n > 0 && current_hit.is_multiple_of(every_n) {
                            let new_vel = crate::evaluator::velocity_overshoot::clamp_note_velocity(
                                nom_vel * boost,
                            );
                            with_step_velocity_lock(item, new_vel)
                        } else {
                            item.clone()
                        }
                    })
                    .collect();
                Some(RuntimeValue::Array(out))
            }
            "vel" | "vels" | "velocity" | "velocities" | "accents" => {
                if let Some(Expression::Sweep {
                    from, to, curve, ..
                }) = args.first()
                {
                    let from_v = self.eval_expression(from, env).as_f64().max(0.0);
                    let to_v = self.eval_expression(to, env).as_f64().max(0.0);
                    let curve_str = curve
                        .as_ref()
                        .map(|c| self.eval_expression(c, env).as_str());
                    return Some(RuntimeValue::Array(
                        theory_melody::pattern_transforms::ramp_pattern_velocities(
                            arr,
                            from_v,
                            to_v,
                            curve_str.as_deref(),
                        ),
                    ));
                }
                if let Some(na) = named_args
                    && let (Some(f_e), Some(t_e)) = (na.get("from"), na.get("to"))
                {
                    let from_v = self.eval_expression(f_e, env).as_f64().max(0.0);
                    let to_v = self.eval_expression(t_e, env).as_f64().max(0.0);
                    let curve_str = na
                        .get("curve")
                        .map(|c| self.eval_expression(c, env).as_str());
                    return Some(RuntimeValue::Array(
                        theory_melody::pattern_transforms::ramp_pattern_velocities(
                            arr,
                            from_v,
                            to_v,
                            curve_str.as_deref(),
                        ),
                    ));
                }
                let vals = match args.first().map(|a| self.eval_expression(a, env)) {
                    Some(RuntimeValue::Array(v_arr)) => v_arr
                        .iter()
                        .map(|v| v.as_f64().max(0.0))
                        .collect::<Vec<f64>>(),
                    Some(RuntimeValue::Number(v)) => alloc::vec![v.max(0.0)],
                    _ => Vec::new(),
                };
                Some(RuntimeValue::Array(
                    theory_melody::pattern_transforms::scale_pattern_velocities(arr, &vals),
                ))
            }
            "gate" | "gates" => {
                let vals = match args.first().map(|a| self.eval_expression(a, env)) {
                    Some(RuntimeValue::Array(g_arr)) => g_arr
                        .iter()
                        .map(|g| g.as_f64().clamp(0.05, 4.0))
                        .collect::<Vec<f64>>(),
                    Some(RuntimeValue::Number(g)) => alloc::vec![g.clamp(0.05, 4.0)],
                    _ => Vec::new(),
                };
                Some(RuntimeValue::Array(theory_melody::apply_step_articulation(
                    arr,
                    Some(&vals),
                    None,
                    None,
                )))
            }
            "cutoff" | "cutoffs" | "cut" | "lpf" => {
                let vals = match args.first().map(|a| self.eval_expression(a, env)) {
                    Some(RuntimeValue::Array(c_arr)) => c_arr
                        .iter()
                        .map(|c| match c {
                            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                                crate::theory::parse_note(s.trim())
                                    .map_or_else(|| c.as_f64(), |n| n.freq)
                            }
                            other => other.as_f64(),
                        })
                        .collect::<Vec<f64>>(),
                    Some(RuntimeValue::Number(c)) => alloc::vec![c],
                    _ => Vec::new(),
                };
                Some(RuntimeValue::Array(theory_melody::apply_step_articulation(
                    arr,
                    None,
                    None,
                    Some(&vals),
                )))
            }
            "voice_lead" => {
                let root = self.root.clone();
                let scale = self.scale.clone();
                Some(RuntimeValue::Array(
                    theory_melody::pattern_transforms::voice_lead_pattern(arr, &root, &scale),
                ))
            }
            _ => None,
        }
    }

    /// Evaluates `.every(n, q | fn)` over whole passes/cycles (`SPEC.md` §6):
    /// emits `n - 1` passes of `arr` followed by one pass of `q` (or `fn(arr)`).
    fn eval_every_array_method(
        &mut self,
        arr: &[RuntimeValue],
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let n_expr = args
            .first()
            .or_else(|| named_args.and_then(|na| na.get("n").or_else(|| na.get("every"))));
        let n = n_expr
            .map_or(2usize, |e| {
                self.eval_expression(e, env).as_f64().round().max(1.0) as usize
            })
            .max(1);
        let mut out = Vec::with_capacity(arr.len() * n);
        for _ in 0..n.saturating_sub(1) {
            out.extend_from_slice(arr);
        }
        let alt_expr = args
            .get(1)
            .or_else(|| named_args.and_then(|na| na.get("with").or_else(|| na.get("then"))));
        let Some(second) = alt_expr else {
            out.extend_from_slice(arr);
            return RuntimeValue::Array(out);
        };
        let alt_val = self.eval_expression(second, env);
        let final_pass = match alt_val {
            RuntimeValue::Lambda {
                params,
                body,
                env: lambda_env,
            } => {
                let mut local_env = lambda_env.child_scope_with_capacity(params.len());
                if let Some(p0) = params.first() {
                    local_env.set(p0.clone(), RuntimeValue::Array(arr.to_vec()));
                }
                if let Some(p1) = params.get(1) {
                    local_env.set(p1.clone(), RuntimeValue::Number(n as f64));
                }
                self.eval_expression(&body, &mut local_env)
            }
            RuntimeValue::Function { .. } => {
                let self_pat = RuntimeValue::Array(arr.to_vec());
                self.invoke_callable_with_values(alt_val, &[self_pat], env)
                    .unwrap_or_else(|| RuntimeValue::Array(arr.to_vec()))
            }
            other => other,
        };
        match final_pass {
            RuntimeValue::Array(alt_items) => out.extend(alt_items),
            RuntimeValue::Number(shift) => {
                for item in arr {
                    out.push(crate::evaluator::expressions::transpose_pattern_value(
                        item, shift,
                    ));
                }
            }
            other => out.push(other),
        }
        RuntimeValue::Array(out)
    }

    fn invoke_callable_with_values(
        &mut self,
        callable: RuntimeValue,
        arg_vals: &[RuntimeValue],
        caller_env: &Environment,
    ) -> Option<RuntimeValue> {
        let RuntimeValue::Function {
            params,
            body,
            lexical_env,
        } = callable
        else {
            return None;
        };
        let base_env = lexical_env.as_deref().unwrap_or(caller_env);
        let mut local_env = base_env.child_scope_with_capacity(params.len());
        for (idx, param) in params.iter().enumerate() {
            if let Some(val) = arg_vals.get(idx) {
                local_env.set(param.clone(), val.clone());
            }
        }
        let mut last = RuntimeValue::Number(0.0);
        for (idx, stmt) in body.iter().enumerate() {
            if idx + 1 == body.len()
                && let crate::types::Statement::ExpressionStatement { expression, .. } = stmt
            {
                last = self.eval_expression(expression, &mut local_env);
            } else if let Some(ret) = self.eval_statement(stmt, &mut local_env) {
                return Some(ret);
            }
        }
        Some(last)
    }

    /// Handles `sometimes`/`often`/`rarely` with optional lambda on arrays.
    fn eval_probabilistic_array_method(
        &mut self,
        arr: &[RuntimeValue],
        method_lower: &str,
        args: &[Expression],
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        let default_prob = match method_lower {
            "often" => 0.75,
            "rarely" => 0.25,
            _ => 0.5,
        };
        let (prob, lambda_opt) = if let Some(first) = args.first() {
            let v = self.eval_expression(first, env);
            match v {
                RuntimeValue::Number(n) => {
                    let p = n.clamp(0.0, 1.0);
                    let l = if let Some(second) = args.get(1) {
                        let v2 = self.eval_expression(second, env);
                        match v2 {
                            RuntimeValue::Lambda {
                                params,
                                body,
                                env: l_env,
                            } => Some((params, body, l_env)),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    (p, l)
                }
                RuntimeValue::Lambda {
                    params,
                    body,
                    env: l_env,
                } => (default_prob, Some((params, body, l_env))),
                _ => (default_prob, None),
            }
        } else {
            (default_prob, None)
        };
        if let Some((params, body, lambda_env)) = lambda_opt {
            if self.rng.gen_bool(prob) {
                let mut local_env = lambda_env.child_scope_with_capacity(params.len());
                if let Some(p) = params.first() {
                    local_env.set(p.clone(), RuntimeValue::Array(arr.to_vec()));
                }
                let res = self.eval_expression(&body, &mut local_env);
                if let RuntimeValue::Array(_) = res {
                    return Some(res);
                }
                let mut mapped = Vec::with_capacity(arr.len());
                for (i, item) in arr.iter().enumerate() {
                    local_env.reset_child_scope(&lambda_env, params.len());
                    if let Some(p) = params.first() {
                        local_env.set(p.clone(), item.clone());
                    }
                    if let Some(p2) = params.get(1) {
                        local_env.set(p2.clone(), RuntimeValue::Number(i as f64));
                    }
                    mapped.push(self.eval_expression(&body, &mut local_env));
                }
                return Some(RuntimeValue::Array(mapped));
            }
            return Some(RuntimeValue::Array(arr.to_vec()));
        }
        None
    }

    /// Parses micro-timing jitter duration (converted to beats) and velocity spread for `.humanize(...)`.
    pub(crate) fn parse_humanize_args(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> (f64, f64) {
        let default_timing_secs = 0.005; // 5ms default
        let default_vel_spread = 0.08;

        let mut timing_beats = None;
        let mut vel_spread = None;

        if let Some(n) = named_args {
            if let Some(t_expr) = n
                .get("timing")
                .or_else(|| n.get("time"))
                .or_else(|| n.get("jitter"))
                .or_else(|| n.get("t"))
            {
                timing_beats = Some(self.eval_timing_expr_to_beats(t_expr, env));
            }
            if let Some(v_expr) = n
                .get("velocity")
                .or_else(|| n.get("vel"))
                .or_else(|| n.get("spread"))
                .or_else(|| n.get("amt"))
                .or_else(|| n.get("amount"))
                .or_else(|| n.get("humanize"))
                .or_else(|| n.get("v"))
            {
                vel_spread = Some(self.eval_expression(v_expr, env).as_f64().abs());
            }
        }

        if let Some(first) = args.first()
            && timing_beats.is_none()
        {
            let is_time_unit = matches!(
                first,
                Expression::NumberLiteral {
                    unit: Some(u),
                    ..
                } if matches!(u.as_str(), "ms" | "s" | "sec" | "secs" | "beats" | "beat" | "bt")
            );
            if is_time_unit || args.len() >= 2 {
                timing_beats = Some(self.eval_timing_expr_to_beats(first, env));
            } else {
                let v = self.eval_expression(first, env).as_f64().abs();
                if v <= 0.05 && v > 0.0 {
                    timing_beats = Some(v * (self.bpm / 60.0));
                } else if v <= 1.0 {
                    vel_spread = Some(v);
                    timing_beats = Some((default_timing_secs * v) * (self.bpm / 60.0));
                } else {
                    timing_beats = Some(v * (self.bpm / 60.0));
                }
            }
        }
        if let Some(second) = args.get(1)
            && vel_spread.is_none()
        {
            vel_spread = Some(self.eval_expression(second, env).as_f64().abs());
        }

        let final_timing_beats = timing_beats.unwrap_or(default_timing_secs * (self.bpm / 60.0));
        let final_vel_spread = vel_spread.unwrap_or(default_vel_spread);
        (final_timing_beats, final_vel_spread)
    }

    /// Evaluates a duration/timing expression into musical beats at current BPM.
    pub(crate) fn eval_timing_expr_to_beats(
        &mut self,
        expr: &Expression,
        env: &mut Environment,
    ) -> f64 {
        if let Expression::UnaryExpression {
            operator, argument, ..
        } = expr
        {
            let inner = self.eval_timing_expr_to_beats(argument, env);
            return if operator == "-" { -inner } else { inner };
        }
        if let Expression::NumberLiteral { value, unit, .. } = expr {
            match unit.as_deref() {
                Some("ms") => (*value / 1000.0) * (self.bpm / 60.0),
                Some("s" | "sec" | "secs") => *value * (self.bpm / 60.0),
                Some("beats" | "beat" | "bt") => *value,
                Some("bar" | "bars" | "m" | "measures") => *value * self.beats_per_bar,
                _ => {
                    let v = *value;
                    if v.abs() < 0.1 && v != 0.0 {
                        v * (self.bpm / 60.0)
                    } else {
                        v
                    }
                }
            }
        } else {
            let v = self.eval_expression(expr, env).as_f64();
            if v.abs() < 0.1 && v != 0.0 {
                v * (self.bpm / 60.0)
            } else {
                v
            }
        }
    }
}
