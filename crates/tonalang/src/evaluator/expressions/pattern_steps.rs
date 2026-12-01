//! Fractional pattern-step division (`~/N`, `_/N`, `C4/N`, `<C4 E4>/N`, `C4/2/2`) and
//! parenthesized modified relative-walk steps (`(+2@0.8)/2`, `(+2:2)/2`) inside `[...]` arrays.

use alloc::{boxed::Box, string::ToString, vec::Vec};

use hashbrown::HashMap;

use super::{
    Environment, Evaluator, Expression, RuntimeValue,
    builtins_and_assertions::is_chord_voicing_or_tuple, is_inline_subdivision_expr,
    is_note_velocity_tuple, is_velocity_tuple_literal, wrap_array_db_element,
};
use crate::parser::patterns::{PARAM_RELATIVE_CHROMATIC, PARAM_RELATIVE_STEP, PARAM_STEP_SPAN};

const DEFAULT_UNIT_STEP_SPAN: f64 = 1.0;
const ZERO_SPAN: f64 = 0.0;
const REST_NEG_ZERO: f64 = -0.0;
const CENTS_PER_SEMITONE: f64 = 100.0;
const SEMITONES_PER_OCTAVE: f64 = 12.0;
const INT_SLICE_TOL: f64 = 1.0e-9;

#[must_use]
fn expr_is_unambiguous_pattern_step(expr: &Expression) -> bool {
    match expr {
        Expression::NoteLiteral { .. } | Expression::SliceTransform { .. } => true,
        Expression::Identifier { name, .. } => {
            matches!(name.as_str(), "_" | "~" | "rest" | "X" | "x" | "o")
                || name.starts_with('_')
                || crate::theory::drum_voice_note(name).is_some()
                || crate::theory::parse_note(name).is_some()
        }
        Expression::ParamLock { params, .. } => {
            params.contains_key(PARAM_STEP_SPAN)
                || params.contains_key("chord_cluster")
                || params.contains_key("polyrhythm_layers")
                || params.contains_key("hold")
        }
        Expression::BinaryExpression { operator, left, .. }
            if operator == "/" || operator == "*" =>
        {
            expr_is_unambiguous_pattern_step(left)
        }
        Expression::ArrayLiteral { elements, .. } => {
            elements.iter().any(expr_is_unambiguous_pattern_step)
        }
        _ => false,
    }
}

#[must_use]
fn extract_num_and_unit(expr: &Expression) -> Option<(f64, Option<&str>)> {
    match expr {
        Expression::NumberLiteral { value, unit, .. } => Some((*value, unit.as_deref())),
        Expression::MemberAccess {
            object, property, ..
        } => match object.as_ref() {
            Expression::NumberLiteral { value, .. } => Some((*value, Some(property.as_str()))),
            _ => None,
        },
        _ => None,
    }
}

#[must_use]
fn resolve_signed_relative_delta(sign: f64, value: f64, unit: Option<&str>) -> Option<(bool, f64)> {
    match unit {
        Some("semitones" | "semitone" | "st") => Some((true, sign * value)),
        Some("cents" | "cent") => Some((true, sign * value / CENTS_PER_SEMITONE)),
        Some("octave" | "octaves" | "oct") => Some((true, sign * value * SEMITONES_PER_OCTAVE)),
        None => Some((false, sign * value)),
        Some(_) => None,
    }
}

impl Evaluator {
    /// Evaluates a sequencing pattern argument (`smp [...]`, `drums [...]`, polyrhythm layer),
    /// enabling fractional step division (`1/2`, `2/2`, `0/2`) on integer slice indices.
    pub(crate) fn eval_seq_pattern_expr(
        &mut self,
        expr: &Expression,
        env: &mut Environment,
    ) -> RuntimeValue {
        match expr {
            Expression::ArrayLiteral { elements, .. } => {
                self.eval_array_literal_with_context(elements, true, env)
            }
            _ => self.eval_expression(expr, env),
        }
    }

    pub(super) fn eval_array_literal_with_context(
        &mut self,
        elements: &[Expression],
        force_pattern_step_context: bool,
        env: &mut Environment,
    ) -> RuntimeValue {
        self.pattern_array_depth += 1;
        let mut arr = Vec::new();
        let is_vel_tuple = is_velocity_tuple_literal(elements);
        let has_hold_element = elements.iter().any(
            |e| matches!(e, Expression::ParamLock { params, .. } if params.contains_key("hold")),
        );
        let is_pattern_step_context = !is_vel_tuple
            && (force_pattern_step_context
                || (elements.len() >= 2 && elements.iter().any(expr_is_unambiguous_pattern_step)));
        for el in elements {
            self.push_evaluated_array_element(
                el,
                (is_pattern_step_context, is_vel_tuple, has_hold_element),
                &mut arr,
                env,
            );
        }
        self.pattern_array_depth = self.pattern_array_depth.saturating_sub(1);
        RuntimeValue::Array(arr)
    }

    fn push_evaluated_array_element(
        &mut self,
        el: &Expression,
        (is_pattern_ctx, is_vel_tuple, has_hold_element): (bool, bool, bool),
        arr: &mut Vec<RuntimeValue>,
        env: &mut Environment,
    ) {
        if let Expression::ParamLock { target, params, .. } = el
            && let Some(hold_expr) = params.get("hold")
        {
            arr.extend(self.eval_hold_param_lock(target, hold_expr, env));
            return;
        }
        if let Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } = el
            && operator == "*"
        {
            let count = self.eval_expression(right, env).as_f64();
            if count >= 1.0 && count.fract() == 0.0 {
                let n = count as usize;
                if let Expression::Identifier { name, .. } = &**left
                    && (name == "_" || name == "rest")
                {
                    arr.extend(core::iter::repeat_n(RuntimeValue::Number(REST_NEG_ZERO), n));
                    return;
                }
                let raw_left = if is_pattern_ctx {
                    self.eval_seq_pattern_expr(left, env)
                } else {
                    self.eval_expression(left, env)
                };
                let l_val = wrap_array_db_element(left, raw_left);
                if let RuntimeValue::Array(sub_arr) = l_val {
                    for _ in 0..n {
                        arr.extend(sub_arr.clone());
                    }
                } else {
                    arr.extend(core::iter::repeat_n(l_val, n));
                }
                return;
            }
        }
        if let Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } = el
            && operator == "/"
            && let Some(div_step) =
                self.try_eval_pattern_step_division(left, right, is_pattern_ctx, env)
        {
            arr.push(div_step);
            return;
        }
        if let Some(rel) = self.eval_pattern_relative_step_expr(el, env) {
            arr.push(rel);
            return;
        }
        if let Some(stoch) = self.stochastic_from_expr(el, env) {
            arr.push(stoch);
            return;
        }
        let raw_el = if is_pattern_ctx && matches!(el, Expression::ArrayLiteral { .. }) {
            self.eval_seq_pattern_expr(el, env)
        } else {
            self.eval_expression(el, env)
        };
        let val = wrap_array_db_element(el, raw_el);
        let is_multi_rest = match el {
            Expression::Identifier { name, .. } => name.starts_with('_'),
            Expression::MemberAccess { object, .. } => {
                matches!(object.as_ref(), Expression::Identifier { name, .. } if name.starts_with('_'))
            }
            _ => false,
        };
        match val {
            RuntimeValue::Array(sub_arr) => {
                let preserve_sub_arr = is_inline_subdivision_expr(el)
                    || is_vel_tuple
                    || is_note_velocity_tuple(&sub_arr)
                    || (has_hold_element && is_chord_voicing_or_tuple(&sub_arr));
                if is_multi_rest || !preserve_sub_arr {
                    arr.extend(sub_arr);
                } else {
                    arr.push(RuntimeValue::Array(sub_arr));
                }
            }
            _ => arr.push(val),
        }
    }

    /// Recognizes a pattern relative-walk step (`+2`, `-1`, `+7st`, `+2@0.8`, `+2:2`,
    /// `+2(cutoff: 2khz)`), including parenthesized forms where the parser has not rewritten
    /// `UnaryExpression("+" | "-", SliceTransform | ParamLock)`.
    pub(super) fn eval_pattern_relative_step_expr(
        &mut self,
        el: &Expression,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        if let Some(simple) = super::relative_step_from_expr(el) {
            return Some(simple);
        }
        let Expression::UnaryExpression {
            operator, argument, ..
        } = el
        else {
            return None;
        };
        let sign = match operator.as_str() {
            "+" => 1.0,
            "-" => -1.0,
            _ => return None,
        };
        match argument.as_ref() {
            Expression::SliceTransform {
                index,
                duration,
                velocity,
                ..
            } => {
                let signed_delta = sign * (*index as f64);
                let mut params = HashMap::new();
                if let Some(d) = duration {
                    params.insert("duration".to_string(), RuntimeValue::Number(*d));
                    params.insert(PARAM_STEP_SPAN.to_string(), RuntimeValue::Number(*d));
                }
                if let Some(v) = velocity {
                    params.insert("velocity".to_string(), RuntimeValue::Number(*v));
                }
                Some(RuntimeValue::ParamLocked {
                    base: Box::new(RuntimeValue::RelativeStep {
                        chromatic: false,
                        delta: signed_delta,
                    }),
                    params,
                })
            }
            Expression::ParamLock {
                target: inner_target,
                params: inner_params,
                ..
            } => {
                let (chromatic, signed_delta, extra_dur, extra_vel) =
                    if let Expression::SliceTransform {
                        index,
                        duration,
                        velocity,
                        ..
                    } = inner_target.as_ref()
                    {
                        (false, sign * (*index as f64), *duration, *velocity)
                    } else {
                        let (val, unit) = extract_num_and_unit(inner_target)?;
                        let (ch, delta) = resolve_signed_relative_delta(sign, val, unit)?;
                        (ch, delta, None, None)
                    };
                let mut params = HashMap::new();
                for (k, v_expr) in inner_params {
                    let evaluated = self.eval_step_lock_param_expr(k, v_expr, false, env);
                    params.insert(k.clone(), evaluated);
                }
                params.insert(
                    PARAM_RELATIVE_STEP.to_string(),
                    RuntimeValue::Number(signed_delta),
                );
                if chromatic {
                    params.insert(
                        PARAM_RELATIVE_CHROMATIC.to_string(),
                        RuntimeValue::Number(1.0),
                    );
                }
                if let Some(d) = extra_dur {
                    params
                        .entry("duration".to_string())
                        .or_insert(RuntimeValue::Number(d));
                    params
                        .entry(PARAM_STEP_SPAN.to_string())
                        .or_insert(RuntimeValue::Number(d));
                }
                if let Some(v) = extra_vel {
                    params
                        .entry("velocity".to_string())
                        .or_insert(RuntimeValue::Number(v));
                }
                Some(RuntimeValue::ParamLocked {
                    base: Box::new(RuntimeValue::RelativeStep {
                        chromatic,
                        delta: signed_delta,
                    }),
                    params,
                })
            }
            _ => None,
        }
    }

    /// Evaluates fractional step division `left / right` inside a pattern array (`[C4 ~/2 _/2]`,
    /// `[C4/2/2 E4/4]`, `smp [0 ~/2 _/2 1/2 2/2]`), returning `None` for plain numeric arithmetic
    /// (`[1/2, 3/4]`).
    pub(super) fn try_eval_pattern_step_division(
        &mut self,
        left: &Expression,
        right: &Expression,
        is_pattern_step_context: bool,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        if let Expression::NumberLiteral { value, unit, .. } = left {
            let is_non_neg_unitless_int = unit.is_none()
                && value.is_finite()
                && *value >= ZERO_SPAN
                && (*value - libm::round(*value)).abs() <= INT_SLICE_TOL;
            if !(is_pattern_step_context && is_non_neg_unitless_int) {
                return None;
            }
        }
        if let Expression::Identifier { name, .. } = left
            && matches!(env.get(name.as_str()), Some(RuntimeValue::Number(_)))
        {
            return None;
        }
        let denom = self.eval_expression(right, env).as_f64();
        if !denom.is_finite() || denom <= ZERO_SPAN {
            return None;
        }
        let base_val = if let Expression::BinaryExpression {
            operator,
            left: inner_left,
            right: inner_right,
            ..
        } = left
            && operator == "/"
        {
            self.try_eval_pattern_step_division(
                inner_left,
                inner_right,
                is_pattern_step_context,
                env,
            )?
        } else if let Expression::Identifier { name, .. } = left
            && matches!(name.as_str(), "_" | "rest")
        {
            RuntimeValue::Number(REST_NEG_ZERO)
        } else if let Some(rel) = self.eval_pattern_relative_step_expr(left, env) {
            rel
        } else {
            let mut val = wrap_array_db_element(left, self.eval_expression(left, env));
            if let Expression::Identifier { name, .. } = left
                && matches!(val, RuntimeValue::NodeRef(_))
            {
                val = RuntimeValue::Str(name.to_string());
            }
            val
        };
        match base_val {
            RuntimeValue::ParamLocked { base, mut params } => {
                let prev_span = params
                    .get(PARAM_STEP_SPAN)
                    .map_or(DEFAULT_UNIT_STEP_SPAN, RuntimeValue::as_f64);
                params.insert(
                    PARAM_STEP_SPAN.to_string(),
                    RuntimeValue::Number(prev_span / denom),
                );
                Some(RuntimeValue::ParamLocked { base, params })
            }
            other => {
                let mut params = HashMap::new();
                params.insert(
                    PARAM_STEP_SPAN.to_string(),
                    RuntimeValue::Number(DEFAULT_UNIT_STEP_SPAN / denom),
                );
                Some(RuntimeValue::ParamLocked {
                    base: Box::new(other),
                    params,
                })
            }
        }
    }
}
