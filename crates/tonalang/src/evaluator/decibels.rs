//! `N.db` literals bound to linear-amplitude parameters (SPEC: `.gain(db)`).
//!
//! Unit suffixes are erased during evaluation (`6.db` evaluates to `6.0`). That is right for
//! parameters that are themselves in decibels (thresholds, EQ band gains, send levels), but wrong
//! for linear-amplitude parameters (`gain`, `vol`, `level`, `amp`): `gain(6.db)` would multiply
//! the signal by six and `gain(0.db)` would mute it. These helpers convert such literals to linear
//! gain while the unit is still visible in the syntax tree.

use super::{Environment, Evaluator, Expression, RuntimeValue};

/// Unit suffix of a decibel literal (`-6.db`).
const DECIBEL_UNIT: &str = "db";
/// Full-scale decibel unit suffix (`-6.dbfs`).
const DECIBEL_FS_UNIT: &str = "dbfs";
/// Bare infinity identifier (`-inf`, `-inf.db`).
const INF_IDENT: &str = "inf";
/// Combined infinity-decibel identifier (`-infdb`).
const INF_DB_IDENT: &str = "infdb";
/// Combined infinity-dBFS identifier (`-infdbfs`).
const INF_DBFS_IDENT: &str = "infdbfs";
/// Unary operator negating a literal (`-6.db`).
const NEGATE_OPERATOR: &str = "-";
/// Unary operator explicitly marking a positive literal (`+3.db`).
const PLUS_OPERATOR: &str = "+";
/// Binary division operator used for tempo-synced musical divisions (`1/8`, `3/16`).
const DIVIDE_OPERATOR: &str = "/";
/// Number of quarter-note beats in a standard whole note (`4/4`).
const BEATS_PER_WHOLE_NOTE: f64 = 4.0;
/// Seconds per minute for tempo conversions.
const SECONDS_PER_MINUTE: f64 = 60.0;
/// Fallback BPM if tempo is non-positive.
const FALLBACK_BPM: f64 = 120.0;

#[inline]
#[must_use]
const fn is_db_unit_name(name: &str) -> bool {
    name.eq_ignore_ascii_case(DECIBEL_UNIT) || name.eq_ignore_ascii_case(DECIBEL_FS_UNIT)
}

/// Returns `true` when `expr` spells negative-infinity decibels (`-infdb`, `-inf`, `-infdbfs`,
/// `-inf.db`, `-inf.dbfs`).
#[must_use]
pub fn is_neg_inf_db_expr(expr: &Expression) -> bool {
    match expr {
        Expression::UnaryExpression {
            operator, argument, ..
        } if operator == NEGATE_OPERATOR => match argument.as_ref() {
            Expression::Identifier { name, .. } => {
                name.eq_ignore_ascii_case(INF_IDENT)
                    || name.eq_ignore_ascii_case(INF_DB_IDENT)
                    || name.eq_ignore_ascii_case(INF_DBFS_IDENT)
            }
            Expression::MemberAccess {
                object, property, ..
            } => {
                is_db_unit_name(property)
                    && matches!(
                        object.as_ref(),
                        Expression::Identifier { name, .. } if name.eq_ignore_ascii_case(INF_IDENT)
                    )
            }
            _ => false,
        },
        Expression::MemberAccess {
            object, property, ..
        } if is_db_unit_name(property) => matches!(
            object.as_ref(),
            Expression::UnaryExpression {
                operator,
                argument,
                ..
            } if operator == NEGATE_OPERATOR
                && matches!(
                    argument.as_ref(),
                    Expression::Identifier { name, .. } if name.eq_ignore_ascii_case(INF_IDENT)
                )
        ),
        _ => false,
    }
}

/// The signed decibel value of a `N.db` or `-infdb` literal, looking through a unary `+` / `-`.
/// The unit is either attached by the lexer (`unit: Some("db")`) or parsed as a member access.
#[must_use]
pub fn decibel_literal(expr: &Expression) -> Option<f64> {
    if is_neg_inf_db_expr(expr) {
        return Some(f64::from(crate::automation_shape::DB_SILENCE_FLOOR));
    }
    match expr {
        Expression::NumberLiteral {
            value,
            unit: Some(unit),
            ..
        } if is_db_unit_name(unit) => Some(*value),
        Expression::MemberAccess {
            object, property, ..
        } if is_db_unit_name(property) => match object.as_ref() {
            Expression::NumberLiteral {
                value, unit: None, ..
            } => Some(*value),
            Expression::UnaryExpression {
                operator, argument, ..
            } => {
                let Expression::NumberLiteral {
                    value, unit: None, ..
                } = argument.as_ref()
                else {
                    return None;
                };
                match operator.as_str() {
                    NEGATE_OPERATOR => Some(-*value),
                    PLUS_OPERATOR => Some(*value),
                    _ => None,
                }
            }
            _ => None,
        },
        Expression::UnaryExpression {
            operator, argument, ..
        } => {
            let magnitude = decibel_literal(argument)?;
            match operator.as_str() {
                NEGATE_OPERATOR => Some(-magnitude),
                PLUS_OPERATOR => Some(magnitude),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Evaluates a constant unitless scalar expression (`2`, `-0.5`, `(1 + 2) * 0.5`).
#[must_use]
pub fn unitless_scalar_const_expr(expr: &Expression) -> Option<f64> {
    const MULTIPLY_OPERATOR: &str = "*";
    const ZERO_SCALAR: f64 = 0.0;

    match expr {
        Expression::NumberLiteral {
            value, unit: None, ..
        } => Some(*value),
        Expression::UnaryExpression {
            operator, argument, ..
        } => match operator.as_str() {
            NEGATE_OPERATOR => unitless_scalar_const_expr(argument).map(|v| -v),
            PLUS_OPERATOR => unitless_scalar_const_expr(argument),
            _ => None,
        },
        Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } => {
            let l = unitless_scalar_const_expr(left)?;
            let r = unitless_scalar_const_expr(right)?;
            match operator.as_str() {
                PLUS_OPERATOR => Some(l + r),
                NEGATE_OPERATOR => Some(l - r),
                MULTIPLY_OPERATOR => Some(l * r),
                DIVIDE_OPERATOR if r != ZERO_SCALAR => Some(l / r),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Evaluates a constant decibel expression (`-12db`, `(lo_g + 6db)`, `-g`, `lo_g * 0.5`),
/// resolving identifier bindings via `lookup_db_ident`.
#[must_use]
pub fn decibel_const_expr<F>(expr: &Expression, lookup_db_ident: &F) -> Option<f64>
where
    F: Fn(&str) -> Option<f64>,
{
    const MULTIPLY_OPERATOR: &str = "*";
    const ZERO_SCALAR: f64 = 0.0;

    if let Some(lit) = decibel_literal(expr) {
        return Some(lit);
    }
    match expr {
        Expression::Identifier { name, .. } => lookup_db_ident(name.as_str()),
        Expression::UnaryExpression {
            operator, argument, ..
        } => match operator.as_str() {
            NEGATE_OPERATOR => decibel_const_expr(argument, lookup_db_ident).map(|v| -v),
            PLUS_OPERATOR => decibel_const_expr(argument, lookup_db_ident),
            _ => None,
        },
        Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } => match operator.as_str() {
            PLUS_OPERATOR => Some(
                decibel_const_expr(left, lookup_db_ident)?
                    + decibel_const_expr(right, lookup_db_ident)?,
            ),
            NEGATE_OPERATOR => Some(
                decibel_const_expr(left, lookup_db_ident)?
                    - decibel_const_expr(right, lookup_db_ident)?,
            ),
            MULTIPLY_OPERATOR => {
                if let (Some(l_db), Some(r_sc)) = (
                    decibel_const_expr(left, lookup_db_ident),
                    unitless_scalar_const_expr(right),
                ) {
                    Some(l_db * r_sc)
                } else if let (Some(l_sc), Some(r_db)) = (
                    unitless_scalar_const_expr(left),
                    decibel_const_expr(right, lookup_db_ident),
                ) {
                    Some(l_sc * r_db)
                } else {
                    None
                }
            }
            DIVIDE_OPERATOR => {
                let l_db = decibel_const_expr(left, lookup_db_ident)?;
                let r_sc = unitless_scalar_const_expr(right)?;
                (r_sc != ZERO_SCALAR).then_some(l_db / r_sc)
            }
            _ => None,
        },
        _ => None,
    }
}

/// Environment metadata key prefix tracking bindings whose runtime value carries decibel (`db`) units.
pub const DB_UNIT_ENV_PREFIX: &str = "__db_unit__";

/// Builds the hidden `Environment` metadata key tracking whether `name` holds a decibel value.
#[must_use]
pub fn db_unit_env_key(name: &str) -> alloc::string::String {
    alloc::format!("{DB_UNIT_ENV_PREFIX}{name}")
}

/// Returns the numeric dB value of `name` in `env` when `name` was bound from a decibel expression.
#[must_use]
pub fn env_ident_db_value(name: &str, env: &Environment) -> Option<f64> {
    let key = db_unit_env_key(name);
    if !matches!(env.get(&key), Some(RuntimeValue::Bool(true))) {
        return None;
    }
    env.get(name).map(RuntimeValue::as_f64)
}

/// Evaluates `expr` as a decibel value when `expr` is a literal or arithmetic combination of
/// decibel literals and `__db_unit__*` bindings in `env`.
#[must_use]
pub fn decibel_expr_in_env(expr: &Expression, env: &Environment) -> Option<f64> {
    decibel_const_expr(expr, &|ident| env_ident_db_value(ident, env))
}

/// Environment metadata key prefix tracking bindings bound from a musical division (`1/8`).
pub const DIVISION_UNIT_ENV_PREFIX: &str = "__division_unit__";

/// Builds the hidden `Environment` metadata key tracking whether `name` holds a musical division.
#[must_use]
pub fn division_unit_env_key(name: &str) -> alloc::string::String {
    alloc::format!("{DIVISION_UNIT_ENV_PREFIX}{name}")
}

/// Unit a binding carries beyond its numeric value. A value passed through a variable, a `fn`
/// parameter or a preset parameter keeps this tag, so `wobble(1/8)` reaching `Lfo(rate: rate)`
/// converts exactly like the literal `Lfo(rate: 1/8)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindingUnit {
    /// A plain number, note, pattern or node.
    Plain,
    /// A decibel value (`-6db`).
    Decibels,
    /// A musical division (`1/8`, `3/16`, `1/8t`); the bound number is the fraction of a whole note.
    MusicalDivision,
}

impl BindingUnit {
    /// Unit of `expr` as written, resolving identifiers through the tags in `env`.
    #[must_use]
    pub fn of_expr(expr: &Expression, env: &Environment) -> Self {
        if decibel_expr_in_env(expr, env).is_some() {
            Self::Decibels
        } else if musical_division_fraction_in_env(expr, env).is_some() {
            Self::MusicalDivision
        } else {
            Self::Plain
        }
    }
}

/// Sets or shadows one boolean unit tag across lexical parent scopes in `env`.
fn set_or_shadow_unit_tag(key: alloc::string::String, is_set: bool, env: &mut Environment) {
    if is_set {
        env.set(key, RuntimeValue::Bool(true));
    } else if matches!(env.get(&key), Some(RuntimeValue::Bool(true))) {
        env.set(key, RuntimeValue::Bool(false));
    }
}

/// Records the unit of binding `name` in `env`, clearing any tag left by an earlier binding.
pub fn set_binding_unit_in_env(name: &str, unit: BindingUnit, env: &mut Environment) {
    set_or_shadow_unit_tag(db_unit_env_key(name), unit == BindingUnit::Decibels, env);
    set_or_shadow_unit_tag(
        division_unit_env_key(name),
        unit == BindingUnit::MusicalDivision,
        env,
    );
}

/// Records the unit of binding `name` in `env` from the expression it was bound to.
pub fn sync_binding_db_unit_in_env(name: &str, value_expr: &Expression, env: &mut Environment) {
    let unit = BindingUnit::of_expr(value_expr, env);
    set_binding_unit_in_env(name, unit, env);
}

/// Clears the unit tags of `name` in `env` when it is bound to a unitless runtime value.
pub fn clear_binding_db_unit_in_env(name: &str, env: &mut Environment) {
    set_binding_unit_in_env(name, BindingUnit::Plain, env);
}

impl Evaluator {
    pub(crate) fn bind_fx_preset_formal_params(
        &mut self,
        header: &crate::types::FxStep,
        args: &[Expression],
        named_args: Option<&super::HashMap<alloc::string::String, Expression>>,
        caller_env: &mut Environment,
        preset_env: &mut Environment,
    ) {
        let formal_names: alloc::vec::Vec<alloc::string::String> = header
            .args
            .iter()
            .filter_map(|a| match a {
                Expression::StringLiteral { value, .. } => Some(value.clone()),
                _ => None,
            })
            .collect();
        for (idx, param_expr) in header.args.iter().enumerate() {
            let Expression::StringLiteral {
                value: param_name, ..
            } = param_expr
            else {
                continue;
            };
            let matched_kwarg = named_args.and_then(|n| {
                n.get(param_name).or_else(|| {
                    n.iter()
                        .find(|(k, _)| {
                            crate::evaluator::strict_diagnostics::resolve_fx_preset_formal_name(
                                &formal_names,
                                k,
                            ) == Some(param_name.as_str())
                        })
                        .map(|(_, v)| v)
                })
            });
            if let Some(caller_named) = matched_kwarg {
                let unit = BindingUnit::of_expr(caller_named, caller_env);
                let val = self.eval_expression(caller_named, caller_env);
                preset_env.set(param_name.clone(), val);
                set_binding_unit_in_env(param_name, unit, preset_env);
            } else if let Some(caller_pos) = args.get(idx) {
                let unit = BindingUnit::of_expr(caller_pos, caller_env);
                let val = self.eval_expression(caller_pos, caller_env);
                preset_env.set(param_name.clone(), val);
                set_binding_unit_in_env(param_name, unit, preset_env);
            } else if let Some(def_expr) = header.named_args.get(param_name) {
                let unit = BindingUnit::of_expr(def_expr, preset_env);
                let val = self.eval_expression(def_expr, preset_env);
                preset_env.set(param_name.clone(), val);
                set_binding_unit_in_env(param_name, unit, preset_env);
            }
        }
    }
}

/// Returns `true` when `param_name` is a linear-amplitude parameter (`gain`, `vol`, `volume`, `level`, `amp`).
#[must_use]
pub fn is_linear_gain_parameter(param_name: &str) -> bool {
    crate::audio_engine_bridge::is_linear_amplitude_param("", param_name)
}

/// Linear gain for a decibel literal bound to a linear-amplitude parameter (`gain(6.db)` ≈ ×2,
/// `gain(0.db)` = unity, `gain(-infdb)` = `0.0`). `None` for any other expression or parameter.
#[must_use]
pub fn linear_gain_literal(
    module_type: &str,
    param_name: &str,
    expr: &Expression,
) -> Option<RuntimeValue> {
    let decibels = decibel_const_expr(expr, &|_| None)?;
    crate::audio_engine_bridge::is_linear_amplitude_param(module_type, param_name).then(|| {
        RuntimeValue::Number(f64::from(crate::automation_shape::db_ramp_value_to_linear(
            decibels as f32,
        )))
    })
}

/// Environment-aware linear gain conversion supporting imported `__db_unit__*` constants.
#[must_use]
pub fn linear_gain_literal_in_env(
    module_type: &str,
    param_name: &str,
    expr: &Expression,
    env: &Environment,
) -> Option<RuntimeValue> {
    if let Some(lit) = linear_gain_literal(module_type, param_name, expr) {
        return Some(lit);
    }
    let decibels = decibel_expr_in_env(expr, env)?;
    crate::audio_engine_bridge::is_linear_amplitude_param(module_type, param_name).then(|| {
        RuntimeValue::Number(f64::from(crate::automation_shape::db_ramp_value_to_linear(
            decibels as f32,
        )))
    })
}

/// Extracts a positive unitless musical division fraction (`1/4`, `1/8`, `1/12`, `1/16`, `3/16`)
/// from a binary `/` expression of two unitless number literals.
fn musical_division_fraction(expr: &Expression) -> Option<f64> {
    match expr {
        Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } if operator == DIVIDE_OPERATOR => match (left.as_ref(), right.as_ref()) {
            (
                Expression::NumberLiteral {
                    value: num,
                    unit: None,
                    ..
                },
                Expression::NumberLiteral {
                    value: den, unit, ..
                },
            ) if *num > 0.0 && *den > 0.0 => match unit.as_deref() {
                None => Some(*num / *den),
                Some(u) if u.eq_ignore_ascii_case("t") || u.eq_ignore_ascii_case("triplet") => {
                    Some((*num / *den) * (2.0 / 3.0))
                }
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

/// Fraction of a whole note that `expr` denotes: a division literal, or an identifier bound from
/// one (tracked by [`BindingUnit::MusicalDivision`]).
#[must_use]
pub fn musical_division_fraction_in_env(expr: &Expression, env: &Environment) -> Option<f64> {
    musical_division_fraction(expr).or_else(|| {
        let Expression::Identifier { name, .. } = expr else {
            return None;
        };
        let name = name.as_str();
        matches!(
            env.get(&division_unit_env_key(name)),
            Some(RuntimeValue::Bool(true))
        )
        .then(|| env.get(name).map(RuntimeValue::as_f64))
        .flatten()
        .filter(|fraction| *fraction > 0.0)
    })
}

/// Converts a tempo-synced musical division literal (`1/4`, `1/8`, `1/12`, `1/16`, `3/16`) into:
/// - **Hz** (`(bpm / 60.0) / (fraction * 4.0)`) when bound to an LFO rate parameter (`Lfo.rate`,
///   `freq`, `frequency`, `speed`, or `lfo_rate` on a synth);
/// - **Seconds** (`(fraction * 4.0) * (60.0 / bpm)`) when bound to a delay time parameter
///   (`Delay.time`, `PingPongDelay.time`, `GrainDelay.time`).
///
/// See SPEC §9 (`Lfo` `rate: 1/8`) and §11 (`delay(time: 3/16)`).
pub fn tempo_synced_division_literal(
    module_type: &str,
    param_name: &str,
    expr: &Expression,
    bpm: f64,
) -> Option<RuntimeValue> {
    tempo_synced_division(
        module_type,
        param_name,
        musical_division_fraction(expr)?,
        bpm,
    )
}

/// [`tempo_synced_division_literal`] for an expression that may also be an identifier bound from
/// a division (a `fn` or preset parameter, or a variable).
#[must_use]
pub fn tempo_synced_division_in_env(
    module_type: &str,
    param_name: &str,
    expr: &Expression,
    bpm: f64,
    env: &Environment,
) -> Option<RuntimeValue> {
    let fraction = musical_division_fraction_in_env(expr, env)?;
    tempo_synced_division(module_type, param_name, fraction, bpm)
}

/// Converts `fraction` of a whole note for `param_name` on `module_type` (see
/// [`tempo_synced_division_literal`]).
fn tempo_synced_division(
    module_type: &str,
    param_name: &str,
    fraction: f64,
    bpm: f64,
) -> Option<RuntimeValue> {
    let safe_bpm = if bpm > 0.0 { bpm } else { FALLBACK_BPM };
    let beats = fraction * BEATS_PER_WHOLE_NOTE;

    let mod_lower = module_type.to_ascii_lowercase();
    let param_lower = param_name.to_ascii_lowercase();

    let is_lfo_rate = param_lower == "lfo_rate"
        || (matches!(
            mod_lower.as_str(),
            "lfo"
                | "tremolo"
                | "phaser"
                | "chorus"
                | "flanger"
                | "autopan"
                | "auto_pan"
                | "autofilter"
                | "auto_filter"
                | "ringmodulator"
                | "ring_modulator"
                | "vibrato"
        ) && matches!(
            param_lower.as_str(),
            "rate" | "freq" | "frequency" | "speed"
        ));
    if is_lfo_rate {
        let hz = (safe_bpm / SECONDS_PER_MINUTE) / beats;
        return Some(RuntimeValue::Number(hz));
    }

    let is_delay_time = matches!(
        mod_lower.as_str(),
        "delay" | "pingpongdelay" | "ping_pong_delay" | "graindelay" | "grain_delay"
    ) && matches!(param_lower.as_str(), "time" | "delay_time" | "delay");
    if is_delay_time {
        let seconds = beats * (SECONDS_PER_MINUTE / safe_bpm);
        return Some(RuntimeValue::Number(seconds));
    }

    None
}

impl Evaluator {
    /// Converts a literal written in a unit the engine does not take directly: a decibel value
    /// for a linear-amplitude parameter ([`linear_gain_literal_in_env`]) or a tempo-synced
    /// musical division for a modulator rate / delay time ([`tempo_synced_division_literal`]).
    /// Declarations, section assignments and step sequences all convert through this one helper,
    /// so `wub.rate = 1/16` inside a section means the same as `Lfo(rate: 1/16)`.
    #[must_use]
    pub(crate) fn unit_converted_param_literal(
        &self,
        module_type: &str,
        param_name: &str,
        expr: &Expression,
        env: &Environment,
    ) -> Option<RuntimeValue> {
        linear_gain_literal_in_env(module_type, param_name, expr, env)
            .or_else(|| tempo_synced_division_in_env(module_type, param_name, expr, self.bpm, env))
    }

    /// Evaluates `expr` as the value of `param_name` on a `module_type` node, converting decibel
    /// literals for linear-amplitude parameters ([`linear_gain_literal`]) and tempo-synced musical
    /// divisions for LFO rate / delay time parameters ([`tempo_synced_division_literal`]).
    pub(crate) fn eval_param_value(
        &mut self,
        module_type: &str,
        param_name: &str,
        expr: &Expression,
        env: &mut Environment,
    ) -> RuntimeValue {
        let val = self
            .unit_converted_param_literal(module_type, param_name, expr, env)
            .unwrap_or_else(|| self.eval_expression(expr, env));
        let canonical_mod = crate::audio_engine_bridge::resolve_canonical_module(module_type);
        if let Some(num) =
            super::routing_graph::resolve_symbolic_enum_param(module_type, param_name, &val)
                .or_else(|| {
                    super::routing_graph::resolve_section_symbolic_enum_param(
                        &canonical_mod,
                        param_name,
                        &val,
                    )
                })
        {
            RuntimeValue::Number(num)
        } else {
            val
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        compile,
        types::constants::{MODULE_AMPLIFIER, PARAM_GAIN},
    };

    /// Tolerance of the fast dB→linear approximation (+6 dB evaluates to 1.9934, exact 1.9953).
    const GAIN_TOLERANCE: f64 = 5e-3;

    fn assert_gain(script: &str, expected: f64) {
        let graph = compile(script).graph.expect("script compiles to a graph");
        let gains: Vec<f64> = graph
            .nodes
            .values()
            .filter(|node| node.module_type == MODULE_AMPLIFIER || node.id == "lead")
            .filter_map(|node| {
                node.params
                    .get(PARAM_GAIN)
                    .and_then(serde_json::Value::as_f64)
            })
            .collect();
        assert!(
            gains
                .iter()
                .any(|gain| (gain - expected).abs() < GAIN_TOLERANCE),
            "expected a linear gain of {expected} in {gains:?} for:\n{script}\nnodes: {:#?}",
            graph.nodes
        );
    }

    #[test]
    fn positive_decibel_trim_is_linear_gain_not_a_multiplier() {
        assert_gain(
            r#"lead = Saw().gain(6db)
lead > out"#,
            1.995,
        );
    }

    #[test]
    fn zero_decibel_trim_is_unity_not_silence() {
        assert_gain(
            r#"lead = Saw().gain(0db)
lead > out"#,
            1.0,
        );
    }

    #[test]
    fn negative_and_explicitly_positive_decibel_trims_convert() {
        assert_gain(
            r#"lead = Saw().gain(-6db)
lead > out"#,
            0.501,
        );
        assert_gain(
            r#"lead = Saw().gain(+6db)
lead > out"#,
            1.995,
        );
        assert_gain(
            r#"lead = Saw()
amp = Amplifier(gain: -6db)
lead > amp > out"#,
            0.501,
        );
    }

    #[test]
    fn unitless_gain_stays_linear() {
        assert_gain(
            r#"lead = Saw().gain(0.5)
lead > out"#,
            0.5,
        );
    }

    #[test]
    fn tempo_synced_lfo_rate_divisions_convert_to_hz() {
        let script = r"
bpm: 140
l4 = Lfo(rate: 1/4, shape: #sine)
l8 = Lfo(rate: 1/8, shape: #sine)
l12 = Lfo(rate: 1/12, shape: #sine)
l16 = Lfo(rate: 1/16, shape: #sine)
";
        let graph = compile(script).graph.expect("script compiles");
        let rate_of = |id: &str| -> f64 {
            graph.nodes[id]
                .params
                .get("rate")
                .and_then(serde_json::Value::as_f64)
                .expect("rate param")
        };
        assert!((rate_of("l4") - 140.0 / 60.0).abs() < 1e-4);
        assert!((rate_of("l8") - (140.0 / 60.0) * 2.0).abs() < 1e-4);
        assert!((rate_of("l12") - (140.0 / 60.0) * 3.0).abs() < 1e-4);
        assert!((rate_of("l16") - (140.0 / 60.0) * 4.0).abs() < 1e-4);
    }

    #[test]
    fn tempo_synced_delay_time_divisions_convert_to_seconds() {
        let script = r"
bpm: 140
d8 = PingPongDelay(time: 1/8, feedback: 0.25, mix: 0.16)
d_dot8 = Delay(time: 3/16, feedback: 0.35, mix: 0.20)
";
        let graph = compile(script).graph.expect("script compiles");
        let time_of = |id: &str| -> f64 {
            graph.nodes[id]
                .params
                .get("time")
                .and_then(serde_json::Value::as_f64)
                .expect("time param")
        };
        assert!((time_of("d8") - 0.5 * (60.0 / 140.0)).abs() < 1e-5);
        assert!((time_of("d_dot8") - 0.75 * (60.0 / 140.0)).abs() < 1e-5);
    }

    #[test]
    fn symbolic_enum_params_resolve_for_vowel_detection_mode_and_noise_color() {
        let script = r"
vox = Formant(vowel: #ooh, res: 0.85)
comp = Compressor(detection_mode: #rms, ratio: 4.0)
vinyl = Noise(color: #pink, gain: -24db)
dust = Noise(color: #crackle, gain: -30db)
#sec 4bars {
    at(2bars, Target: vox, Param: vowel, Value: #ooh)
}
";
        let compiled = compile(script);
        assert!(
            compiled.diagnostics.is_empty(),
            "unexpected diagnostics: {:?}",
            compiled.diagnostics
        );
        let graph = compiled.graph.expect("script compiles");
        let param_of = |id: &str, key: &str| -> f64 {
            graph.nodes[id]
                .params
                .get(key)
                .and_then(serde_json::Value::as_f64)
                .unwrap_or_else(|| panic!("missing {id}.{key} in {:?}", graph.nodes[id].params))
        };
        assert!((param_of("vox", "vowel") - 1.0).abs() < 1e-6);
        assert!((param_of("comp", "detection_mode") - 1.0).abs() < 1e-6);
        assert!((param_of("vinyl", "color") - 0.25).abs() < 1e-6);
        assert!((param_of("dust", "color") - 2.0).abs() < 1e-6);
        let has_at_vowel = graph.events.iter().any(|ev| {
            ev.event_type == "automate"
                && ev.target_id == "vox"
                && ev.params.get("parameter").and_then(|v| v.as_str()) == Some("vowel")
                && ev
                    .params
                    .get("to")
                    .and_then(serde_json::Value::as_f64)
                    .is_some_and(|v| (v - 1.0).abs() < 1e-6)
        });
        assert!(has_at_vowel, "expected at() vowel automation to 1.0");
    }

    #[test]
    fn unused_binding_emits_warning_while_underscore_and_used_are_clean() {
        let script = concat!(
            "\nlet dead_pat = [C3, E3, G3, B3]\n",
            "let _ignored_pat = [D3, F3, A3, C4]\n",
            "#[al",
            "low(unused)]\n",
            "let allowed_pat = [G3, B3, D4]\n",
            "let used_pat = [C3, G3]\n",
            "let bass = Bass()\n",
            "#sec(4.bars) {\n",
            "    bass.play(used_pat)\n",
            "}\n",
        );
        let res = compile(script);
        let warnings: Vec<&str> = res
            .diagnostics
            .iter()
            .filter(|d| d.severity == "warning" && d.message.contains("unused binding"))
            .map(|d| d.message.as_str())
            .collect();
        assert!(
            warnings
                .iter()
                .any(|m| m.contains("unused binding 'dead_pat' (declared at line 2)")),
            "expected unused binding warning for dead_pat, got: {warnings:?}"
        );
        assert!(
            !warnings.iter().any(|m| m.contains("_ignored_pat")
                || m.contains("allowed_pat")
                || m.contains("used_pat")
                || m.contains("bass")),
            "expected no warnings on used/ignored/allowed bindings, got: {warnings:?}"
        );
    }
}
