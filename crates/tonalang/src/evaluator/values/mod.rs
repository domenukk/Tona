//! Runtime values, environments, and deterministic pseudo-random generator.

mod environment;
#[cfg(test)]
mod tests;

use alloc::{
    boxed::Box,
    string::{String, ToString},
    vec::Vec,
};

pub use environment::Environment;
use hashbrown::HashMap;

use crate::types::Statement;

#[derive(Debug, Clone)]
pub struct Rng {
    pub state: u64,
}

impl Rng {
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x853c_49e6_748f_ea9b
            } else {
                seed
            },
        }
    }

    pub const fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.state = x;
        x
    }

    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() & 0x001F_FFFF_FFFF_FFFF) as f64 / (0x0020_0000_0000_0000_u64 as f64)
    }

    pub const fn gen_range(&mut self, min: usize, max: usize) -> usize {
        if max <= min {
            return min;
        }
        min + (self.next_u64() as usize % (max - min))
    }

    pub fn gen_bool(&mut self, chance: f64) -> bool {
        self.next_f64() < chance
    }

    pub fn sample_weighted_index(&mut self, weights: Option<&[f64]>, len: usize) -> usize {
        if len == 0 {
            return 0;
        }
        if let Some(ws) = weights
            && !ws.is_empty()
        {
            let mut total = 0.0_f64;
            let mut last_positive = None;
            for (idx, &w) in ws.iter().take(len).enumerate() {
                if w.is_finite() && w > 0.0 {
                    total += w;
                    last_positive = Some(idx);
                }
            }
            if total > 0.0
                && let Some(fallback_idx) = last_positive
            {
                let target = self.next_f64() * total;
                let mut acc = 0.0_f64;
                for (idx, &w) in ws.iter().take(len).enumerate() {
                    if w.is_finite() && w > 0.0 {
                        acc += w;
                        if acc > target {
                            return idx;
                        }
                    }
                }
                return fallback_idx;
            }
        }
        self.gen_range(0, len)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RuntimeValue {
    Number(f64),
    Str(String),
    Bool(bool),
    Array(Vec<Self>),
    Object(HashMap<String, Self>),
    NodeRef(String),
    Pattern(Vec<bool>),
    ParamTarget {
        node_id: String,
        param_name: String,
    },
    Function {
        params: Vec<String>,
        body: Vec<Statement>,
        lexical_env: Option<alloc::rc::Rc<Environment>>,
    },
    Lambda {
        params: Vec<String>,
        body: alloc::boxed::Box<crate::types::Expression>,
        env: Environment,
    },
    ParamLocked {
        base: alloc::boxed::Box<Self>,
        params: HashMap<String, Self>,
    },
    SliceTransform {
        index: usize,
        pitch_shift: Option<f64>,
        reverse: bool,
        duration: Option<f64>,
        velocity: Option<f64>,
    },
    SynthDefinition {
        name: String,
        params: Vec<(String, Option<crate::types::Expression>)>,
        body: Vec<Statement>,
        lexical_env: Option<alloc::rc::Rc<Environment>>,
    },
    /// A relative pitch step inside a melodic pattern (SPEC §0.6): `+2` / `-1` move by scale
    /// degrees; `+N.semitones` / `+N.st` move chromatically. Resolved against a running melodic
    /// cursor at schedule time. In non-melodic numeric contexts it coerces to its signed delta.
    RelativeStep {
        /// `true` = chromatic (semitone) step; `false` = diatonic (scale-degree) step.
        chromatic: bool,
        /// Signed step amount (degrees when diatonic, semitones when chromatic).
        delta: f64,
    },
    /// A per-trigger stochastic choice (SPEC §0.6): `choose(a, b, …)` or a probabilistic step
    /// `?p`. Kept symbolic through pattern materialization and re-resolved per (repetition, step)
    /// with the seeded RNG so that repeated triggers can differ.
    Stochastic {
        /// Already-evaluated candidate values. One entry for `?p`; one-or-more for `choose`.
        options: Vec<Self>,
        /// Optional per-option non-negative weights for weighted `choose(items, weights)`.
        weights: Option<Vec<f64>>,
        /// Probability the step sounds at all (`1.0` for `choose`, `p` for `?p`).
        probability: f64,
    },
    /// A per-trigger uniform continuous random range (`rand(min, max)` inside a step parameter lock,
    /// SPEC §4, §5.1, §5.2). Materialized per scheduled trigger via [`Rng::next_f64`].
    RandRange {
        min: f64,
        max: f64,
        db_to_linear: bool,
    },
    /// An FX-only chain-fragment preset (SPEC §0.7), e.g. `preset telephone = > hpf > lpf > drive`.
    /// Stored as an ordered list of FX method applications that are replayed on the receiver when
    /// the preset is used like a builtin method (`lead.telephone()`).
    FxPreset {
        name: String,
        steps: Vec<crate::types::FxStep>,
    },
    /// A macro binding (SPEC §0.7): a named, UNEVALUATED expression expanded at each use site so
    /// that stochastic transforms re-roll per use. Scalar macros (`macro bright = 0.65`) resolve
    /// to their value; transform macros to their (re-)evaluated result; block macros
    /// (`macro lofi = { ... }`) expand their statements at the use site.
    Macro {
        body: alloc::boxed::Box<crate::types::MacroBody>,
    },
    /// A first-class module object encapsulating an isolated namespace environment.
    Module(Box<Environment>),
}

const HALF_MIDPOINT_SCALE: f64 = 0.5;
/// Internal `ParamLocked` metadata key preserving `db`/`dbfs` unit origin on array elements.
pub const PARAM_DB_UNIT_TAG: &str = "__db_unit";

impl RuntimeValue {
    #[must_use]
    pub fn db_unit_value(&self) -> Option<f64> {
        match self {
            Self::ParamLocked { base, params } if params.contains_key(PARAM_DB_UNIT_TAG) => {
                Some(base.as_f64())
            }
            _ => None,
        }
    }

    #[must_use]
    pub fn unwrap_db_unit_scalar(&self) -> &Self {
        match self {
            Self::ParamLocked { base, params }
                if params.len() == 1 && params.contains_key(PARAM_DB_UNIT_TAG) =>
            {
                base.as_ref()
            }
            other => other,
        }
    }

    #[must_use]
    pub const fn is_per_trigger_lock(&self) -> bool {
        matches!(self, Self::Stochastic { .. } | Self::RandRange { .. })
    }

    #[must_use]
    pub fn materialize_step_lock_value(&self, rng: &mut Rng) -> Self {
        match self {
            Self::Stochastic {
                options,
                weights,
                probability,
            } => {
                if options.is_empty() || (*probability < 1.0 && !rng.gen_bool(*probability)) {
                    return Self::Number(0.0);
                }
                let idx = rng.sample_weighted_index(weights.as_deref(), options.len());
                options[idx].materialize_step_lock_value(rng)
            }
            Self::RandRange {
                min,
                max,
                db_to_linear,
            } => {
                let sampled = *min + rng.next_f64() * (*max - *min);
                let out = if *db_to_linear {
                    f64::from(audio_engine::fast_math::db_to_linear(sampled as f32))
                } else {
                    sampled
                };
                Self::Number(out)
            }
            other => other.clone(),
        }
    }

    #[must_use]
    pub fn materialize_step_lock_map(
        locks: &HashMap<String, Self>,
        rng: &mut Rng,
    ) -> HashMap<String, Self> {
        locks
            .iter()
            .map(|(k, v)| (k.clone(), v.materialize_step_lock_value(rng)))
            .collect()
    }

    #[must_use]
    pub fn as_f64(&self) -> f64 {
        match self {
            Self::Number(n) => *n,
            Self::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Self::SliceTransform { index, .. } => *index as f64,
            Self::ParamLocked { base, .. } => base.as_f64(),
            Self::Str(s) => {
                if let Some(note) = crate::theory::parse_note(s) {
                    note.midi
                } else {
                    s.parse::<f64>().unwrap_or(0.0)
                }
            }
            Self::RelativeStep { delta, .. } => *delta,
            Self::Stochastic { options, .. } => options.first().map_or(0.0, Self::as_f64),
            Self::RandRange {
                min,
                max,
                db_to_linear,
            } => {
                let mid = HALF_MIDPOINT_SCALE * (*min + *max);
                if *db_to_linear {
                    f64::from(audio_engine::fast_math::db_to_linear(mid as f32))
                } else {
                    mid
                }
            }
            _ => 0.0,
        }
    }

    #[must_use]
    pub fn to_midi(&self, default_note: f64) -> f64 {
        match self {
            Self::Number(n) => *n,
            Self::Str(s) => crate::theory::parse_note(s).map_or(default_note, |n| n.midi),
            Self::ParamLocked { base, .. } => base.to_midi(default_note),
            Self::Stochastic { options, .. } => options
                .first()
                .map_or(default_note, |v| v.to_midi(default_note)),
            Self::RandRange { min, max, .. } => HALF_MIDPOINT_SCALE * (*min + *max),
            _ => default_note,
        }
    }

    #[must_use]
    pub fn as_bool(&self) -> bool {
        self.is_truthy()
    }

    #[must_use]
    pub fn is_truthy(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Number(n) => *n != 0.0,
            Self::Str(s) => !s.is_empty() && s != "0" && s != "false",
            Self::Array(arr) => !arr.is_empty(),
            Self::Object(map) => !map.is_empty(),
            Self::RelativeStep { delta, .. } => *delta != 0.0,
            Self::NodeRef(_)
            | Self::Pattern(_)
            | Self::ParamTarget { .. }
            | Self::Function { .. }
            | Self::Lambda { .. }
            | Self::ParamLocked { .. }
            | Self::SliceTransform { .. }
            | Self::Stochastic { .. }
            | Self::RandRange { .. }
            | Self::SynthDefinition { .. }
            | Self::FxPreset { .. }
            | Self::Macro { .. }
            | Self::Module(_) => true,
        }
    }

    #[must_use]
    pub fn as_str(&self) -> String {
        match self {
            Self::Str(s) | Self::NodeRef(s) => s.clone(),
            Self::Number(n) => alloc::format!("{n}"),
            Self::Bool(b) => alloc::format!("{b}"),
            Self::SliceTransform { index, .. } => alloc::format!("{index}"),
            Self::ParamLocked { base, .. } => base.as_str(),
            Self::Module(_) => String::from("<module>"),
            Self::Array(arr) => {
                let items: Vec<String> = arr.iter().map(Self::as_str).collect();
                alloc::format!("[{}]", items.join(", "))
            }
            Self::Object(map) => {
                let mut entries: Vec<String> = map
                    .iter()
                    .map(|(k, v)| alloc::format!("{k}: {}", v.as_str()))
                    .collect();
                entries.sort();
                alloc::format!("{{{}}}", entries.join(", "))
            }
            Self::Pattern(p) => {
                let s: String = p.iter().map(|b| if *b { 'x' } else { '.' }).collect();
                alloc::format!("[{s}]")
            }
            Self::RelativeStep { chromatic, delta } => {
                if *chromatic {
                    alloc::format!("{delta:+.0}.st")
                } else {
                    alloc::format!("{delta:+.0}")
                }
            }
            Self::RandRange { min, max, .. } => alloc::format!("rand({min}, {max})"),
            _ => String::new(),
        }
    }

    /// Inverse of [`Self::to_json_val`] for scalar node parameters (numbers, strings, booleans);
    /// structured values keep their JSON text.
    #[must_use]
    pub fn from_json_param(value: &serde_json::Value) -> Self {
        match value {
            serde_json::Value::Number(number) => Self::Number(
                number
                    .as_f64()
                    .or_else(|| number.as_i64().map(|i| i as f64))
                    .or_else(|| number.as_u64().map(|u| u as f64))
                    .unwrap_or(0.0),
            ),
            serde_json::Value::String(text) => Self::Str(text.clone()),
            serde_json::Value::Bool(flag) => Self::Bool(*flag),
            other => Self::Str(other.to_string()),
        }
    }

    #[must_use]
    pub fn to_json_val(&self) -> serde_json::Value {
        match self {
            Self::Number(n) => serde_json::json!(*n),
            Self::Str(s) | Self::NodeRef(s) => serde_json::json!(s),
            Self::Bool(b) => serde_json::json!(*b),
            Self::Array(arr) => {
                serde_json::Value::Array(arr.iter().map(Self::to_json_val).collect())
            }
            Self::Object(obj) => {
                let mut map = serde_json::Map::new();
                for (k, v) in obj {
                    map.insert(k.clone(), v.to_json_val());
                }
                serde_json::Value::Object(map)
            }
            Self::Pattern(p) => serde_json::json!(p),
            Self::ParamTarget {
                node_id,
                param_name,
            } => to_json_object_val(&SerializedParamTarget {
                node_id,
                param_name,
            }),
            Self::Function { params, .. } => {
                to_json_object_val(&SerializedTaggedValue::Function { params })
            }
            Self::Lambda { params, .. } => {
                to_json_object_val(&SerializedTaggedValue::Lambda { params })
            }
            Self::ParamLocked { base, .. } => base.to_json_val(),
            Self::SliceTransform {
                index,
                pitch_shift,
                reverse,
                duration,
                velocity,
            } => to_json_object_val(&SerializedSliceTransform {
                index: *index,
                pitch_shift: *pitch_shift,
                reverse: *reverse,
                duration: *duration,
                velocity: *velocity,
            }),
            Self::SynthDefinition { name, .. } => {
                to_json_object_val(&SerializedTaggedValue::SynthDefinition { name })
            }
            Self::RelativeStep { chromatic, delta } => {
                to_json_object_val(&SerializedTaggedValue::RelativeStep {
                    chromatic: *chromatic,
                    delta: *delta,
                })
            }
            Self::Stochastic {
                options,
                weights,
                probability,
            } => to_json_object_val(&SerializedTaggedValue::Stochastic {
                options: options.iter().map(Self::to_json_val).collect(),
                weights: weights.as_deref(),
                probability: *probability,
            }),
            Self::RandRange {
                min,
                max,
                db_to_linear,
            } => to_json_object_val(&SerializedTaggedValue::RandRange {
                min: *min,
                max: *max,
                db_to_linear: *db_to_linear,
            }),
            Self::FxPreset { name, steps } => {
                to_json_object_val(&SerializedTaggedValue::FxPreset {
                    name,
                    steps: steps.iter().map(|s| s.method.as_str()).collect(),
                })
            }
            Self::Macro { .. } => to_json_object_val(&SerializedTaggedValue::Macro),
            Self::Module(env) => {
                let mut map = serde_json::Map::new();
                for (k, v) in env.values() {
                    if !k.starts_with("__") {
                        map.insert(k.clone(), v.to_json_val());
                    }
                }
                serde_json::Value::Object(map)
            }
        }
    }
}

#[derive(serde::Serialize)]
struct SerializedParamTarget<'a> {
    node_id: &'a str,
    param_name: &'a str,
}

#[derive(serde::Serialize)]
struct SerializedSliceTransform {
    index: usize,
    pitch_shift: Option<f64>,
    reverse: bool,
    duration: Option<f64>,
    velocity: Option<f64>,
}

#[derive(serde::Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum SerializedTaggedValue<'a> {
    Function {
        params: &'a [String],
    },
    Lambda {
        params: &'a [String],
    },
    SynthDefinition {
        name: &'a str,
    },
    RelativeStep {
        chromatic: bool,
        delta: f64,
    },
    Stochastic {
        options: Vec<serde_json::Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        weights: Option<&'a [f64]>,
        probability: f64,
    },
    RandRange {
        min: f64,
        max: f64,
        db_to_linear: bool,
    },
    FxPreset {
        name: &'a str,
        steps: Vec<&'a str>,
    },
    Macro,
}

fn to_json_object_val<T: serde::Serialize>(val: &T) -> serde_json::Value {
    match serde_json::to_value(val) {
        Ok(v) => v,
        Err(err) => {
            tracing::debug!(error = %err, "Failed serializing Value variant to JSON");
            serde_json::Value::Null
        }
    }
}

#[must_use]
pub fn parse_musical_division(div: f64) -> f64 {
    if (div - 0.0625).abs() < 0.001 {
        0.25 // 1/16 note = 0.25 beats
    } else if (div - 0.125).abs() < 0.001 {
        0.50 // 1/8 note = 0.50 beats
    } else if (div - 0.25).abs() < 0.001 {
        1.00 // 1/4 note = 1.00 beat
    } else if (div - 0.50).abs() < 0.001 {
        2.00 // 1/2 note = 2.00 beats
    } else if (div - 0.03125).abs() < 0.0001 {
        0.125 // 1/32 note = 0.125 beats
    } else if (div - (1.0 / 12.0)).abs() < 0.001 {
        1.0 / 3.0 // 8th-note triplet = 0.3333 beats
    } else if (div - (1.0 / 24.0)).abs() < 0.001 {
        1.0 / 6.0 // 16th-note triplet = 0.1667 beats
    } else if (div - (1.0 / 6.0)).abs() < 0.001 {
        2.0 / 3.0 // Quarter-note triplet = 0.6667 beats
    } else if (div - (1.0 / 3.0)).abs() < 0.001 {
        4.0 / 3.0 // Half-note triplet = 1.3333 beats
    } else if div > 0.0 {
        div // Direct duration in beats (e.g. 1.0 beat, 2.0 beats, 4.0 beats for 1.bars, etc.)
    } else {
        0.25
    }
}

/// Parses a time signature value (numeric beats-per-bar or string like `"3/4"`) into beats-per-bar.
///
/// - String `"N/D"` -> `N * (4.0 / D)` beats per bar
/// - Raw positive numeric values are passed through directly.
///
/// Returns `None` if parsing fails.
#[must_use]
pub fn parse_time_signature(val: &RuntimeValue) -> Option<f64> {
    match val {
        RuntimeValue::Number(n) => (*n > 0.0).then_some(*n),
        RuntimeValue::Str(s) => {
            let parts: Vec<&str> = s.split('/').collect();
            if parts.len() == 2
                && let (Ok(num), Ok(den)) = (
                    parts[0].trim().parse::<f64>(),
                    parts[1].trim().parse::<f64>(),
                )
                && num > 0.0
                && den > 0.0
            {
                return Some(num * (4.0 / den));
            }
            None
        }
        _ => None,
    }
}

/// Evaluates a time-signature AST expression (`meter: 4/4`, `meter: 7/8`, `meter: "3/4"`, or scalar beats-per-bar)
/// directly from the AST before `/` folds numerator and denominator into a single float.
pub(crate) fn eval_time_signature_parts(
    eval: &mut super::Evaluator,
    expr: &crate::types::Expression,
    env: &mut Environment,
) -> Option<(u8, u8, f64)> {
    if let crate::types::Expression::BinaryExpression {
        operator,
        left,
        right,
        ..
    } = expr
        && operator == "/"
    {
        let num = eval.eval_expression(left, env).as_f64();
        let den = eval.eval_expression(right, env).as_f64();
        return (num > 0.0 && den > 0.0).then(|| {
            (
                (num.round() as u8).clamp(1, 64),
                (den.round() as u8).clamp(1, 64),
                num * (4.0 / den),
            )
        });
    }
    let val = eval.eval_expression(expr, env);
    if let RuntimeValue::Str(ref s) = val {
        let parts: Vec<&str> = s.split('/').collect();
        if parts.len() == 2
            && let (Ok(num), Ok(den)) = (
                parts[0].trim().parse::<f64>(),
                parts[1].trim().parse::<f64>(),
            )
            && num > 0.0
            && den > 0.0
        {
            return Some((
                (num.round() as u8).clamp(1, 64),
                (den.round() as u8).clamp(1, 64),
                num * (4.0 / den),
            ));
        }
    }
    parse_time_signature(&val).map(|bpb| ((bpb.round() as u8).clamp(1, 64), 4, bpb))
}

pub(crate) fn eval_time_signature_expr(
    eval: &mut super::Evaluator,
    expr: &crate::types::Expression,
    env: &mut Environment,
) -> Option<f64> {
    eval_time_signature_parts(eval, expr, env).map(|(_, _, bpb)| bpb)
}

/// Evaluates whether two runtime values are semantically equal for equality comparisons (`==`, `assert_eq`).
#[must_use]
pub fn values_are_equal(l: &RuntimeValue, r: &RuntimeValue) -> bool {
    let l = l.unwrap_db_unit_scalar();
    let r = r.unwrap_db_unit_scalar();
    match (l, r) {
        (RuntimeValue::Bool(a), RuntimeValue::Bool(b)) => a == b,
        (RuntimeValue::Number(a), RuntimeValue::Number(b)) => {
            if a.is_nan() || a.is_nan() {
                false
            } else {
                (a - b).abs() < 1e-6
            }
        }
        (RuntimeValue::Str(a), RuntimeValue::Str(b)) => {
            if a == b {
                return true;
            }
            if let (Some(n1), Some(n2)) =
                (crate::theory::parse_note(a), crate::theory::parse_note(b))
            {
                return (n1.midi - n2.midi).abs() < 1e-6;
            }
            false
        }
        (RuntimeValue::Str(s), RuntimeValue::Number(n))
        | (RuntimeValue::Number(n), RuntimeValue::Str(s)) => {
            if let Some(note) = crate::theory::parse_note(s) {
                (note.midi - n).abs() < 1e-6
            } else {
                match s.parse::<f64>() {
                    Ok(val) => (val - n).abs() < 1e-6,
                    Err(err) => {
                        tracing::trace!(raw = %s, error = %err, "String value is non-numeric during equality check");
                        false
                    }
                }
            }
        }
        (RuntimeValue::Array(a), RuntimeValue::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| values_are_equal(x, y))
        }
        (RuntimeValue::Object(a), RuntimeValue::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, v)| b.get(k).is_some_and(|bv| values_are_equal(v, bv)))
        }
        (RuntimeValue::NodeRef(a), RuntimeValue::NodeRef(b) | RuntimeValue::Str(b))
        | (RuntimeValue::Str(b), RuntimeValue::NodeRef(a)) => a == b,
        (RuntimeValue::Pattern(a), RuntimeValue::Pattern(b)) => a == b,
        (
            RuntimeValue::ParamTarget {
                node_id: n1,
                param_name: p1,
            },
            RuntimeValue::ParamTarget {
                node_id: n2,
                param_name: p2,
            },
        ) => n1 == n2 && p1 == p2,
        (
            RuntimeValue::RelativeStep {
                chromatic: c1,
                delta: d1,
            },
            RuntimeValue::RelativeStep {
                chromatic: c2,
                delta: d2,
            },
        ) => c1 == c2 && (d1 - d2).abs() < 1e-6,
        (RuntimeValue::RelativeStep { delta, .. }, RuntimeValue::Number(n))
        | (RuntimeValue::Number(n), RuntimeValue::RelativeStep { delta, .. }) => {
            (delta - n).abs() < 1e-6
        }
        (
            RuntimeValue::SliceTransform {
                index: i1,
                pitch_shift: ps1,
                reverse: r1,
                duration: d1,
                velocity: v1,
            },
            RuntimeValue::SliceTransform {
                index: i2,
                pitch_shift: ps2,
                reverse: r2,
                duration: d2,
                velocity: v2,
            },
        ) => i1 == i2 && r1 == r2 && ps1 == ps2 && d1 == d2 && v1 == v2,
        (
            RuntimeValue::ParamLocked {
                base: b1,
                params: p1,
            },
            RuntimeValue::ParamLocked {
                base: b2,
                params: p2,
            },
        ) => {
            values_are_equal(b1, b2)
                && p1.len() == p2.len()
                && p1
                    .iter()
                    .all(|(k, v)| p2.get(k).is_some_and(|pv| values_are_equal(v, pv)))
        }
        (
            RuntimeValue::RandRange {
                min: a1,
                max: b1,
                db_to_linear: d1,
            },
            RuntimeValue::RandRange {
                min: a2,
                max: b2,
                db_to_linear: d2,
            },
        ) => d1 == d2 && (a1 - a2).abs() < 1e-6 && (b1 - b2).abs() < 1e-6,
        _ => false,
    }
}
