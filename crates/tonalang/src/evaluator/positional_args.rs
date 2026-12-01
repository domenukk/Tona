//! Positional argument binding for module constructors and chain devices (SPEC §8.2).
//!
//! Positional arguments bind, in order, to the module's declared parameter order as reported by
//! the module registry (`ModuleRegistry::get_call_positional_parameters`). There are no
//! per-module positional tables in the evaluator: adding or reordering a module's declared
//! parameters changes its positional signature everywhere at once.

use alloc::{format, string::String};

use hashbrown::HashMap;

use super::{Environment, Evaluator, RuntimeValue, constants::SEVERITY_ERROR};
use crate::types::{
    Diagnostic, Expression,
    constants::{MODULE_DRUM_MACHINE, MODULE_POLY_SYNTH, PARAM_PITCH, PARAM_TUNE},
};

const DRUM_NEUTRAL_PITCH_F64: f64 = 0.5;
const DRUM_SEMITONE_SPAN_F64: f64 = 24.0;
const SEMITONES_PER_OCTAVE_F64: f64 = 12.0;
pub const DRUM_PITCH_UNIT_HZ_MARKER: &str = "__drum_pitch_unit_hz";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrumPitchExprUnit {
    None,
    Semitones,
    Hz,
}

#[must_use]
pub fn classify_drum_pitch_expr_unit(expr: &Expression) -> DrumPitchExprUnit {
    match expr {
        Expression::NumberLiteral { unit: Some(u), .. } => {
            match u.trim().to_ascii_lowercase().as_str() {
                "st" | "semitone" | "semitones" | "cent" | "cents" => DrumPitchExprUnit::Semitones,
                "hz" | "khz" => DrumPitchExprUnit::Hz,
                _ => DrumPitchExprUnit::None,
            }
        }
        Expression::NoteLiteral { .. } => DrumPitchExprUnit::Hz,
        Expression::UnaryExpression { argument, .. } => classify_drum_pitch_expr_unit(argument),
        Expression::BinaryExpression { left, right, .. } => {
            let l = classify_drum_pitch_expr_unit(left);
            if l == DrumPitchExprUnit::None {
                classify_drum_pitch_expr_unit(right)
            } else {
                l
            }
        }
        _ => DrumPitchExprUnit::None,
    }
}

#[must_use]
pub fn apply_drum_pitch_unit_hint(
    mod_type: &str,
    key: &str,
    expr: &Expression,
    val: RuntimeValue,
    params: &mut HashMap<String, serde_json::Value>,
) -> RuntimeValue {
    if !matches!(key, PARAM_PITCH | PARAM_TUNE) {
        return val;
    }
    let canonical = crate::audio_engine_bridge::resolve_canonical_module(mod_type);
    if canonical == MODULE_POLY_SYNTH {
        if classify_drum_pitch_expr_unit(expr) == DrumPitchExprUnit::Semitones
            && let RuntimeValue::Number(st) = val
        {
            return RuntimeValue::Number(libm::exp2(st / SEMITONES_PER_OCTAVE_F64));
        }
        return val;
    }
    if canonical != MODULE_DRUM_MACHINE {
        return val;
    }
    match classify_drum_pitch_expr_unit(expr) {
        DrumPitchExprUnit::Semitones => match val {
            RuntimeValue::Number(st) => RuntimeValue::Number(
                (DRUM_NEUTRAL_PITCH_F64 + st / DRUM_SEMITONE_SPAN_F64).clamp(0.0, 1.0),
            ),
            other => other,
        },
        DrumPitchExprUnit::Hz => {
            params.insert(
                DRUM_PITCH_UNIT_HZ_MARKER.to_string(),
                serde_json::Value::from(1.0),
            );
            val
        }
        DrumPitchExprUnit::None => val,
    }
}

#[must_use]
fn is_physical_seconds_unit_str(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "ms" | "s" | "sec" | "secs" | "second" | "seconds" | "beat" | "beats" | "bar" | "bars"
    )
}

/// Returns `true` when `expr` carries an explicit physical time unit (`s` / `ms`).
#[must_use]
pub fn expr_has_physical_seconds_unit(expr: &Expression) -> bool {
    match expr {
        Expression::NumberLiteral { unit: Some(u), .. } => is_physical_seconds_unit_str(u),
        Expression::MemberAccess { property, .. } => is_physical_seconds_unit_str(property),
        Expression::UnaryExpression { argument, .. } => expr_has_physical_seconds_unit(argument),
        Expression::BinaryExpression { left, right, .. } => {
            expr_has_physical_seconds_unit(left) || expr_has_physical_seconds_unit(right)
        }
        Expression::Choose { choices, .. } => choices.iter().any(expr_has_physical_seconds_unit),
        Expression::Sweep { from, to, .. } => {
            expr_has_physical_seconds_unit(from) || expr_has_physical_seconds_unit(to)
        }
        _ => false,
    }
}

/// Routes `Reverb` `decay:` / `room:` / `room_size:` expressions carrying an explicit physical
/// time unit (`1.4s`, `850ms`) directly to `"rt60"`, while preserving unitless `[0.0, 0.999]`
/// feedback ratios on `"decay"`.
#[must_use]
pub fn resolve_reverb_time_decay_key<'a>(
    mod_type: &str,
    key: &'a str,
    expr: &Expression,
) -> &'a str {
    let canonical = crate::audio_engine_bridge::resolve_canonical_module(mod_type);
    if canonical == crate::types::constants::MODULE_REVERB
        && matches!(
            key.trim().to_ascii_lowercase().as_str(),
            "decay" | "room" | "room_size"
        )
        && expr_has_physical_seconds_unit(expr)
    {
        "rt60"
    } else {
        key
    }
}

#[must_use]
pub fn normalize_drum_semitone_runtime_val(
    mod_type: &str,
    key: &str,
    expr: &Expression,
    val: RuntimeValue,
) -> RuntimeValue {
    let leaf_key = key.rsplit('.').next().unwrap_or(key);
    if !matches!(leaf_key, PARAM_PITCH | PARAM_TUNE)
        || classify_drum_pitch_expr_unit(expr) != DrumPitchExprUnit::Semitones
    {
        return val;
    }
    let canonical = crate::audio_engine_bridge::resolve_canonical_module(mod_type);
    if let RuntimeValue::Number(st) = val {
        if canonical == MODULE_DRUM_MACHINE {
            return RuntimeValue::Number(
                (DRUM_NEUTRAL_PITCH_F64 + st / DRUM_SEMITONE_SPAN_F64).clamp(0.0, 1.0),
            );
        }
        if canonical == MODULE_POLY_SYNTH {
            return RuntimeValue::Number(libm::exp2(st / SEMITONES_PER_OCTAVE_F64));
        }
    }
    val
}

/// A constructor or chain-device call whose positional arguments are being bound.
pub struct PositionalCall<'call> {
    /// Canonical registry module the call instantiates (`Reverb`, `Amplifier`).
    pub canonical: &'call str,
    /// The call as written (`reverb`, `pan`); a callee spelled like a parameter binds it first.
    pub callee: &'call str,
    /// All positional arguments of the call, including leading variant arguments.
    pub args: &'call [Expression],
    /// Number of leading arguments that select the module variant (`Drum(#kick)`) instead of
    /// binding to a parameter.
    pub leading_variant_args: usize,
}

impl Evaluator {
    /// Binds `call.args` to the module's declared parameter order without an inline-modulation
    /// target node (used for pure modulator value constructors like `Lfo(...)`).
    pub(crate) fn bind_positional_args(
        &mut self,
        call: &PositionalCall<'_>,
        params: &mut HashMap<String, serde_json::Value>,
        env: &mut Environment,
    ) {
        self.bind_positional_args_for_node(call, None, params, env);
    }

    /// Binds `call.args` to the module's declared parameter order, wiring inline modulator
    /// expressions (`base + Lfo(...) * depth`) onto `target_node_id` when `Some`.
    pub(crate) fn bind_positional_args_for_node(
        &mut self,
        call: &PositionalCall<'_>,
        target_node_id: Option<&str>,
        params: &mut HashMap<String, serde_json::Value>,
        env: &mut Environment,
    ) {
        let registry = crate::audio_engine_bridge::module_registry();
        let order = registry.get_call_positional_parameters(call.canonical, call.callee);
        let remaining = call.args.get(call.leading_variant_args..).unwrap_or(&[]);
        let start_offset = self.bind_leading_waveform_positional_arg(call, remaining, params, env);
        let bound_args = remaining.iter().skip(start_offset);
        for (index, arg) in bound_args.enumerate() {
            let Some(param) = order.get(index) else {
                self.eval_expression(arg, env);
                self.push_positional_error(format!(
                    "Too many positional arguments for '{callee}': argument {position} has no parameter ('{canonical}' takes {count} positional: {names}). Name the argument instead.",
                    callee = call.callee,
                    position = index + 1,
                    canonical = call.canonical,
                    count = order.len(),
                    names = order.join(", "),
                ));
                continue;
            };
            let named_twice = params
                .keys()
                .any(|key| registry.resolve_parameter_name(call.canonical, key) == *param);
            if named_twice {
                self.eval_expression(arg, env);
                self.push_positional_error(format!(
                    "Parameter '{param}' of '{callee}' is given both positionally and by name.",
                    callee = call.callee,
                ));
                continue;
            }
            let effective_param = resolve_reverb_time_decay_key(call.canonical, param, arg);
            let raw_val = if let Some(node_id) = target_node_id {
                self.eval_node_param_with_inline_modulation(
                    call.canonical,
                    node_id,
                    effective_param,
                    arg,
                    env,
                )
            } else {
                crate::evaluator::routing_graph::tempo_synced_beat_bar_time_literal(
                    call.canonical,
                    effective_param,
                    arg,
                    self.bpm,
                    self.beats_per_bar,
                )
                .unwrap_or_else(|| self.eval_param_value(call.canonical, effective_param, arg, env))
            };
            let value =
                apply_drum_pitch_unit_hint(call.canonical, effective_param, arg, raw_val, params);
            crate::evaluator::routing_graph::insert_normalized_node_param(
                call.canonical,
                effective_param,
                value.clone(),
                matches!(arg, Expression::NoteLiteral { .. }),
                params,
            );
            params
                .entry(effective_param.to_string())
                .or_insert_with(|| value.to_json_val());
        }
    }

    fn bind_leading_waveform_positional_arg(
        &mut self,
        call: &PositionalCall<'_>,
        remaining: &[Expression],
        params: &mut HashMap<String, serde_json::Value>,
        env: &mut Environment,
    ) -> usize {
        if matches!(
            call.canonical,
            crate::types::constants::MODULE_SYNTH
                | crate::types::constants::MODULE_POLY_SYNTH
                | crate::types::constants::MODULE_OSCILLATOR
        ) && let Some(first_arg) = remaining.first()
            && Self::is_synth_waveform_positional_arg(first_arg, env)
        {
            if params.contains_key(crate::types::constants::PARAM_WAVEFORM)
                && crate::audio_engine_bridge::waveform_for_callee(call.callee).is_none()
            {
                self.eval_expression(first_arg, env);
                self.push_positional_error(format!(
                    "Parameter '{}' of '{}' is given both positionally and by name.",
                    crate::types::constants::PARAM_WAVEFORM,
                    call.callee,
                ));
            } else {
                let value = self.eval_param_value(
                    call.canonical,
                    crate::types::constants::PARAM_WAVEFORM,
                    first_arg,
                    env,
                );
                params.insert(
                    crate::types::constants::PARAM_WAVEFORM.to_string(),
                    value.to_json_val(),
                );
            }
            return 1;
        }
        if let Some(enum_param) = leading_enum_param_for_module(call.canonical)
            && let Some(Expression::SymbolTag { tag, .. }) = remaining.first()
        {
            if let Some(val) =
                crate::audio_engine_bridge::instrument_params::resolve_registry_enum_tag(
                    call.canonical,
                    enum_param,
                    tag,
                )
            {
                params.insert(enum_param.to_string(), serde_json::Value::from(val));
            } else {
                params.insert(
                    enum_param.to_string(),
                    serde_json::Value::from(tag.as_str()),
                );
            }
            return 1;
        }
        0
    }

    fn is_synth_waveform_positional_arg(arg: &Expression, env: &Environment) -> bool {
        match arg {
            Expression::Identifier { name, .. } => {
                env.get(name.as_str()).is_none()
                    && crate::theory::parse_note(name.as_str()).is_none()
            }
            Expression::SymbolTag { tag, .. } => {
                crate::theory::parse_note(tag.trim_start_matches('#').trim_start_matches(':'))
                    .is_none()
            }
            Expression::StringLiteral { value, .. } => {
                crate::theory::parse_note(value.as_str()).is_none() && value.parse::<f64>().is_err()
            }
            _ => false,
        }
    }

    fn push_positional_error(&mut self, message: String) {
        self.diagnostics.push(Diagnostic::new(
            message,
            self.current_call_loc.line,
            self.current_call_loc.column,
            SEVERITY_ERROR,
        ));
    }

    #[must_use]
    pub(crate) fn normalize_drum_ramp_endpoint(
        &self,
        tgt_id: &str,
        canonical_mod: &str,
        param_name: &str,
        expr: &Expression,
        raw_val: f64,
    ) -> f64 {
        const DRUM_SEMITONE_HZ_SPLIT: f64 = 16.0;
        const HZ_PITCH_KEY: &str = "__hz_pitch";
        let leaf_param = param_name.rsplit('.').next().unwrap_or(param_name);
        if !matches!(leaf_param, PARAM_PITCH | PARAM_TUNE) {
            return raw_val;
        }
        if canonical_mod == MODULE_POLY_SYNTH {
            return normalize_drum_semitone_runtime_val(
                canonical_mod,
                param_name,
                expr,
                RuntimeValue::Number(raw_val),
            )
            .as_f64();
        }
        if canonical_mod != MODULE_DRUM_MACHINE {
            return raw_val;
        }
        match classify_drum_pitch_expr_unit(expr) {
            DrumPitchExprUnit::Semitones => normalize_drum_semitone_runtime_val(
                canonical_mod,
                param_name,
                expr,
                RuntimeValue::Number(raw_val),
            )
            .as_f64(),
            DrumPitchExprUnit::Hz if raw_val <= DRUM_SEMITONE_HZ_SPLIT => {
                let empty_params = HashMap::new();
                let node_params = self.nodes.get(tgt_id).map_or(&empty_params, |n| &n.params);
                let hz_key = param_name.split_once('.').map_or_else(
                    || alloc::string::String::from(HZ_PITCH_KEY),
                    |(v, _)| alloc::format!("{v}.{HZ_PITCH_KEY}"),
                );
                crate::audio_engine_bridge::translate_runtime_param_updates(
                    MODULE_DRUM_MACHINE,
                    node_params,
                    &hz_key,
                    raw_val,
                )
                .first()
                .map_or(raw_val, |(_, v)| f64::from(*v))
            }
            DrumPitchExprUnit::Hz | DrumPitchExprUnit::None => raw_val,
        }
    }
}

#[must_use]
pub fn leading_enum_param_for_module(canonical: &str) -> Option<&'static str> {
    match canonical {
        "Fm" => Some("algo"),
        "ModalSynth" => Some("material"),
        "Reverb" | "Chorus" | "Delay" | "MultibandComp" | "ControlVoltageOut" => Some("mode"),
        "MasterBus" => Some("preset"),
        "Saturation" => Some("model"),
        "Chordifier" => Some("scheme"),
        "DjMixer" => Some("curve"),
        _ => None,
    }
}
