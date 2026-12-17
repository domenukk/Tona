//! Unit-suffix classification, SI literal scaling, and registry parameter/unit compatibility
//! helpers for [`super`] (`SPEC.md` §7, §8.2, §9, §14.4, §20).

use alloc::{
    format,
    string::{String, ToString},
};

use audio_engine::graph::{ParamUnit as EngineParamUnit, ParameterDefinition};
use hashbrown::HashMap;

use super::super::{Environment, Expression, RuntimeValue};

/// Named arguments accepted by `.follow(...)` / `.drone(...)` (`methods/mod.rs` + `methods/sequencing.rs`).
pub(super) const FOLLOW_ALLOWED_KWARGS: &[&str] = &["dur", "duration", "vel", "gain", "volume"];

/// Named arguments accepted by `.arp(...)` (`methods/sequencing.rs::eval_seq_arp`).
pub(super) const ARP_ALLOWED_KWARGS: &[&str] = &[
    "chord",
    "notes",
    "step",
    "division",
    "rate",
    "speed",
    "mode",
    "pattern",
    "octaves",
    "oct",
    "gate",
    "gates",
    "length",
    "vels",
    "velocities",
    "groove",
    "humanize",
    "human",
    "swing",
    "chance",
    "probability",
    "prob",
    "ratchet",
    "roll",
    "repeat",
    "rep",
    "count",
    "times",
    "dur",
    "duration",
    "len",
    "vel",
    "velocity",
    "gain",
    "volume",
];

/// Named arguments accepted by `.euclid(...)` (`methods/sequencing.rs::eval_seq_euclid`).
pub(super) const EUCLID_ALLOWED_KWARGS: &[&str] = &[
    "hits", "k", "steps", "n", "rotate", "rotation", "offset", "step", "division", "rate", "note",
    "pitch", "vel", "velocity", "gain", "volume", "repeat", "rep", "count", "times", "dur",
    "duration", "len", "length", "swing", "groove", "humanize", "timing", "jitter",
];

/// Primary sweep/window trigger keywords on chained method calls.
const SWEEP_TRIGGER_KWARGS: &[&str] = &["from", "to", "dur", "duration", "sweep"];

/// Control keywords consumed by windowed/sweep chain calls rather than the underlying DSP node.
const SWEEP_WINDOW_CONTROL_KWARGS: &[&str] = &[
    "from",
    "to",
    "dur",
    "duration",
    "sweep",
    "curve",
    "len",
    "length",
    "bars",
    "start",
    "start_beat",
    "end",
    "end_beat",
];

/// Extra modulation-routing keywords consumed by `.lfo(...)` in `methods/automation/filter_and_lfo.rs`.
const LFO_CHAIN_EXTRA_KWARGS: &[&str] = &["param", "target", "amt", "speed"];

/// Floating-point boundary epsilon for `f32` `ParameterDefinition` range checks.
pub const RANGE_EPSILON: f64 = 1.0e-5;
pub(super) const MILLISECONDS_PER_SECOND: f64 = 1_000.0;
const HERTZ_PER_KILOHERTZ: f64 = 1_000.0;
pub(super) const SEMITONES_PER_OCTAVE: f64 = 12.0;
const CENTS_PER_SEMITONE: f64 = 100.0;
const DOTTED_MULTIPLIER: f64 = 1.5;
const TRIPLET_MULTIPLIER: f64 = 2.0 / 3.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExprUnitKind {
    Frequency,
    Time,
    Decibels,
    PitchInterval,
    Percentage,
    Other,
}

#[derive(Debug, Clone, Copy)]
pub struct LiteralQuantity<'a> {
    pub si_value: f64,
    pub unit: Option<&'a str>,
}

#[must_use]
pub fn classify_unit_suffix(raw: &str) -> Option<ExprUnitKind> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "hz" | "khz" => Some(ExprUnitKind::Frequency),
        "ms" | "s" | "sec" | "secs" | "second" | "seconds" | "bar" | "bars" | "m" | "measures"
        | "beat" | "beats" | "bt" | "bts" | "dotted" | "triplet" => Some(ExprUnitKind::Time),
        "db" | "dbfs" | "dbtp" | "lufs" => Some(ExprUnitKind::Decibels),
        "st" | "semitone" | "semitones" | "cent" | "cents" | "oct" | "octave" | "octaves" => {
            Some(ExprUnitKind::PitchInterval)
        }
        "%" => Some(ExprUnitKind::Percentage),
        _ => None,
    }
}

#[must_use]
pub fn is_physical_seconds_unit(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "ms" | "s" | "sec" | "secs" | "second" | "seconds"
    )
}

#[must_use]
pub(super) fn is_reverb_time_unit(raw: &str) -> bool {
    is_physical_seconds_unit(raw)
        || matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "beat" | "beats" | "bar" | "bars"
        )
}

pub const VALID_DRUM_VOICES: &[&str] = &[
    "kick",
    "bd",
    "bass_drum",
    "808",
    "sub_kick",
    "snare",
    "sd",
    "snare_drum",
    "hat_closed",
    "closed_hat",
    "ch",
    "hat",
    "hats",
    "hat_c",
    "hats_c",
    "hihat_closed",
    "shaker",
    "shaker_closed",
    "closed_shaker",
    "maracas",
    "guiro",
    "guiro_short",
    "guacharaca",
    "maracon",
    "cabasa",
    "hat_open",
    "open_hat",
    "oh",
    "hihat_open",
    "hat_o",
    "hats_o",
    "shaker_open",
    "open_shaker",
    "guiro_long",
    "clap",
    "cp",
    "handclap",
    "tambourine",
    "tamb",
    "pandereta",
    "crash",
    "cymbal",
    "ride",
    "ride_cymbal",
    "cowbell",
    "cb",
    "clave",
    "claves",
    "agogo",
    "rim",
    "rimshot",
    "woodblock",
    "tom",
    "tom_1",
    "tom1",
    "tom_2",
    "tom2",
    "tom_3",
    "tom3",
    "tom_hi",
    "tom_mid",
    "tom_lo",
    "high_tom",
    "mid_tom",
    "low_tom",
    "perc",
    "bongo",
    "bongo_hi",
    "hi_bongo",
    "bongo_high",
    "high_bongo",
    "bongo_lo",
    "lo_bongo",
    "low_bongo",
    "conga",
    "conga_hi",
    "hi_conga",
    "conga_high",
    "high_conga",
    "conga_lo",
    "lo_conga",
    "low_conga",
    "quinto",
    "tumba",
    "timbale",
    "timbale_hi",
    "hi_timbale",
    "timbale_lo",
    "lo_timbale",
    "low_timbale",
    "llamador",
    "alegre",
    "tambores",
    "tambor",
];

pub const VALID_VOICE_PRESETS: &[&str] = &[
    "nova",
    "soprano",
    "female",
    "lead",
    "shimmer",
    "airy",
    "whisper",
    "breath",
    "echo",
    "tenor",
    "high_male",
    "fable",
    "alto",
    "warm",
    "onyx",
    "baritone",
    "bass",
    "deep",
    "male",
    "robot",
    "cyber",
    "droid",
    "vocoder",
    "monotone",
    "choir",
    "ensemble",
    "angel",
    "pad",
];

pub const VALID_GROOVE_TAGS: &[&str] = &[
    "straight",
    "vintage_swing",
    "swing60",
    "swing_60",
    "swing54",
    "swing_54",
    "swing62",
    "swing_62",
    "swing66",
    "swing_66",
    "shuffle",
    "triplet",
    "funk",
    "dilla",
    "drunk",
    "wonky",
    "laidback",
    "vaporwave",
    "demarco",
    "slacker",
    "cumbia",
    "latin",
    "outrun",
    "synthwave",
    "nightdrive",
    "french_touch",
    "electro",
    "arp16",
    "pulsing",
    "none",
    "off",
];

pub const VALID_SECTION_TRANSITIONS: &[&str] = &[
    "riser",
    "build",
    "snare_build",
    "climax",
    "wash_out",
    "wash",
    "ambient_wash",
    "space_wash",
    "tape_stop",
    "vinyl_brake",
    "spin_down",
    "filter_drop",
    "drop",
    "sub_drop",
    "glitch",
    "stutter",
    "impact",
    "crash",
    "fill",
    "drum_fill",
    "none",
];

pub const VIDEO_OUT_SYMBOLIC_TAG_PARAMS: &[&str] = &[
    "theme",
    "color_theme",
    "palette",
    "preset",
    "style",
    "preset_id",
    "scene",
    "target_scene",
    "scene_b",
    "morph_target",
    "next_scene",
    "blend_scene",
    "transition",
    "transition_mode",
    "morph_style",
    "blend_mode",
    "spectrum",
    "spectrum_mode",
    "scope",
    "scope_mode",
    "mirror",
    "mirror_mode",
];

#[must_use]
fn scale_literal_to_si(value: f64, unit: Option<&str>, beats_per_bar: f64) -> f64 {
    let Some(u) = unit else {
        return value;
    };
    match u.trim().to_ascii_lowercase().as_str() {
        "ms" => value / MILLISECONDS_PER_SECOND,
        "khz" => value * HERTZ_PER_KILOHERTZ,
        "dotted" => value * DOTTED_MULTIPLIER,
        "triplet" => value * TRIPLET_MULTIPLIER,
        "bar" | "bars" | "m" | "measures" => value * beats_per_bar,
        "octave" | "octaves" | "oct" => value * SEMITONES_PER_OCTAVE,
        "cent" | "cents" => value / CENTS_PER_SEMITONE,
        _ => value,
    }
}

#[must_use]
pub fn extract_literal_quantity(
    expr: &Expression,
    beats_per_bar: f64,
) -> Option<LiteralQuantity<'_>> {
    match expr {
        Expression::NumberLiteral { value, unit, .. } => Some(LiteralQuantity {
            si_value: scale_literal_to_si(*value, unit.as_deref(), beats_per_bar),
            unit: unit.as_deref(),
        }),
        Expression::MemberAccess {
            object, property, ..
        } => match object.as_ref() {
            Expression::NumberLiteral {
                value, unit: None, ..
            } if classify_unit_suffix(property).is_some() => Some(LiteralQuantity {
                si_value: scale_literal_to_si(*value, Some(property.as_str()), beats_per_bar),
                unit: Some(property.as_str()),
            }),
            _ => None,
        },
        Expression::UnaryExpression {
            operator, argument, ..
        } => {
            let mut inner = extract_literal_quantity(argument, beats_per_bar)?;
            match operator.as_str() {
                "-" => {
                    inner.si_value = -inner.si_value;
                    Some(inner)
                }
                "+" => Some(inner),
                _ => None,
            }
        }
        _ => None,
    }
}

const DIAG_QTY_VAL_PREFIX: &str = "__diag_qty_val__";
const DIAG_QTY_UNIT_PREFIX: &str = "__diag_qty_unit__";

#[must_use]
fn extract_raw_const_quantity<'a>(
    expr: &'a Expression,
    env: &'a Environment,
) -> Option<(f64, Option<&'a str>)> {
    match expr {
        Expression::NumberLiteral { value, unit, .. } => Some((*value, unit.as_deref())),
        Expression::MemberAccess {
            object, property, ..
        } => match object.as_ref() {
            Expression::NumberLiteral {
                value, unit: None, ..
            } if classify_unit_suffix(property).is_some() => {
                Some((*value, Some(property.as_str())))
            }
            _ => None,
        },
        Expression::Identifier { name, .. } => {
            let RuntimeValue::Number(v) = env.get(&format!("{DIAG_QTY_VAL_PREFIX}{name}"))? else {
                return None;
            };
            let u_opt = match env.get(&format!("{DIAG_QTY_UNIT_PREFIX}{name}")) {
                Some(RuntimeValue::Str(s)) if !s.is_empty() => Some(s.as_str()),
                _ => None,
            };
            Some((*v, u_opt))
        }
        Expression::UnaryExpression {
            operator, argument, ..
        } => {
            let (v, u) = extract_raw_const_quantity(argument, env)?;
            match operator.as_str() {
                "-" => Some((-v, u)),
                "+" => Some((v, u)),
                _ => None,
            }
        }
        _ => None,
    }
}

#[must_use]
pub fn extract_literal_quantity_in_env<'a>(
    expr: &'a Expression,
    beats_per_bar: f64,
    env: Option<&'a Environment>,
) -> Option<LiteralQuantity<'a>> {
    if let Some(lit) = extract_literal_quantity(expr, beats_per_bar) {
        return Some(lit);
    }
    let e = env?;
    let (raw_val, unit_opt) = extract_raw_const_quantity(expr, e)?;
    Some(LiteralQuantity {
        si_value: scale_literal_to_si(raw_val, unit_opt, beats_per_bar),
        unit: unit_opt,
    })
}

pub fn clear_diag_scalar_quantity(name: &str, env: &mut Environment) {
    env.set(
        format!("{DIAG_QTY_VAL_PREFIX}{name}"),
        RuntimeValue::Bool(false),
    );
}

pub fn sync_diag_scalar_quantity_binding(
    name: &str,
    module_type: Option<&str>,
    rhs: Option<&Expression>,
    env: &mut Environment,
) {
    if module_type.is_none()
        && let Some(expr) = rhs
        && let Some((raw_val, unit_opt)) =
            extract_raw_const_quantity(expr, env).map(|(v, u)| (v, u.map(str::to_string)))
    {
        env.set(
            format!("{DIAG_QTY_VAL_PREFIX}{name}"),
            RuntimeValue::Number(raw_val),
        );
        let unit_val = match unit_opt {
            Some(u) => RuntimeValue::Str(u),
            None => RuntimeValue::Bool(false),
        };
        env.set(format!("{DIAG_QTY_UNIT_PREFIX}{name}"), unit_val);
    } else {
        clear_diag_scalar_quantity(name, env);
    }
}

pub fn seed_diag_scalar_quantities_in_stmts(
    stmts: &[crate::types::Statement],
    env: &mut Environment,
) {
    for stmt in stmts {
        match stmt {
            crate::types::Statement::Declaration {
                name,
                module_type,
                init,
                ..
            } => {
                sync_diag_scalar_quantity_binding(name, module_type.as_deref(), init.as_ref(), env);
            }
            crate::types::Statement::Assignment {
                target: Expression::Identifier { name, .. },
                value,
                ..
            } => {
                sync_diag_scalar_quantity_binding(name.as_str(), None, Some(value), env);
            }
            _ => {}
        }
    }
}

#[must_use]
pub(super) fn has_sweep_window_kwarg(n_args: &HashMap<String, Expression>) -> bool {
    SWEEP_TRIGGER_KWARGS
        .iter()
        .any(|&kw| n_args.contains_key(kw))
}

#[must_use]
pub(super) fn is_sweep_control_kwarg(m_low: &str, param_name: &str) -> bool {
    let lower = param_name.trim().to_ascii_lowercase();
    SWEEP_WINDOW_CONTROL_KWARGS.contains(&lower.as_str())
        || (m_low == "lfo" && LFO_CHAIN_EXTRA_KWARGS.contains(&lower.as_str()))
}

#[must_use]
pub(super) fn resolve_registry_param_key(canonical: &str, param_name: &str) -> String {
    if canonical == crate::types::constants::MODULE_DRUM_MACHINE {
        let leaf = crate::audio_engine_bridge::drum_params::drum_param_leaf(param_name);
        return match leaf.trim().to_ascii_lowercase().as_str() {
            "tune" => "pitch".to_string(),
            "snappy" => "snap".to_string(),
            other => other.to_string(),
        };
    }
    let registry = crate::audio_engine_bridge::module_registry();
    let resolved = registry.resolve_parameter_name(canonical, param_name);
    if resolved != param_name
        || registry
            .get_parameter_definition(canonical, &resolved)
            .is_some()
    {
        return resolved;
    }
    match param_name.trim().to_ascii_lowercase().as_str() {
        "gain" | "vol" | "volume" | "level"
            if canonical == crate::types::constants::MODULE_SAMPLER =>
        {
            "volume".to_string()
        }
        "dur" if crate::evaluator::routing_graph::module_aliases_dur_to_length(canonical) => {
            "length".to_string()
        }
        "thresh" if canonical == audio_engine::modules::names::MODULE_DE_ESSER => {
            "threshold".to_string()
        }
        "pw" | "pulse_width" | "width" | "pwm"
            if canonical == crate::types::constants::MODULE_POLY_SYNTH =>
        {
            "timbre".to_string()
        }
        "pw" | "pulse_width" | "width" if canonical == crate::types::constants::MODULE_SYNTH => {
            "pwm".to_string()
        }
        "pulse_width" | "width" | "pwm"
            if canonical == crate::types::constants::MODULE_OSCILLATOR =>
        {
            "pw".to_string()
        }
        "drv" => "drive".to_string(),
        "wid" => "width".to_string(),
        "res" => "resonance".to_string(),
        "q" if canonical == crate::types::constants::MODULE_LADDER_FILTER => "res".to_string(),
        "damp" => "damping".to_string(),
        "room" | "room_size" if canonical == "Reverb" || canonical == "Spring" => {
            "decay".to_string()
        }
        _ => resolved,
    }
}

#[must_use]
fn allows_dual_unit_bridge_conversion(
    canonical: &str,
    p_key: &str,
    raw_param: &str,
    expr_unit: ExprUnitKind,
) -> bool {
    if expr_unit == ExprUnitKind::Decibels
        && (crate::audio_engine_bridge::is_linear_amplitude_param(canonical, p_key)
            || crate::audio_engine_bridge::is_linear_amplitude_param(canonical, raw_param))
    {
        return true;
    }
    let key_low = p_key.to_ascii_lowercase();
    let raw_low = raw_param.to_ascii_lowercase();
    if canonical == crate::types::constants::MODULE_DRUM_MACHINE {
        if matches!(raw_low.as_str(), "pitch" | "tune") {
            return matches!(
                expr_unit,
                ExprUnitKind::PitchInterval | ExprUnitKind::Frequency
            );
        }
        if matches!(raw_low.as_str(), "tone" | "brightness") {
            return expr_unit == ExprUnitKind::Frequency;
        }
        if matches!(raw_low.as_str(), "decay" | "attack" | "release") {
            return expr_unit == ExprUnitKind::Time;
        }
    }
    if canonical == "Waveguide" {
        if raw_low == "decay" && expr_unit == ExprUnitKind::Time {
            return true;
        }
        if matches!(raw_low.as_str(), "brightness" | "tone") && expr_unit == ExprUnitKind::Frequency
        {
            return true;
        }
    }
    if matches!(
        canonical,
        "PolySynth" | "Synth" | "Fm" | "Wavetable" | "Sampler"
    ) {
        if matches!(
            raw_low.as_str(),
            "pitch" | "tune" | "detune" | "fine" | "cents" | "filter_env_amount" | "transpose"
        ) && expr_unit == ExprUnitKind::PitchInterval
        {
            return true;
        }
        if matches!(raw_low.as_str(), "env_mod" | "filter_env_amount")
            && expr_unit == ExprUnitKind::Frequency
        {
            return true;
        }
        if matches!(
            raw_low.as_str(),
            "glide" | "portamento" | "dur" | "duration"
        ) && expr_unit == ExprUnitKind::Time
        {
            return true;
        }
    }
    if matches!(
        canonical,
        "Delay" | "PingPongDelay" | "GrainDelay" | "MultitapDelay" | "TapeEffect"
    ) && matches!(key_low.as_str(), "time" | "delay_time" | "delay")
        && expr_unit == ExprUnitKind::Time
    {
        return true;
    }
    expr_unit == ExprUnitKind::Percentage
}

#[must_use]
pub(super) fn contains_ignore_ascii_case(list: &[&str], value: &str) -> bool {
    list.iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(value))
}

#[must_use]
fn ends_with_any_ignore_ascii_case(value: &str, suffixes: &[&str]) -> bool {
    suffixes.iter().any(|suffix| {
        value
            .len()
            .checked_sub(suffix.len())
            .and_then(|start| value.get(start..))
            .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
    })
}

#[must_use]
fn starts_with_ignore_ascii_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

const DIMLESS_PORTS: &[&str] = &[
    "ratio",
    "l_ratio",
    "m_ratio",
    "h_ratio",
    "voices",
    "polyphony",
    "max_voices",
    "pan",
    "sustain",
    "filter_sustain",
    "pitch_sustain",
    "q",
    "algo",
    "mix",
    "res",
    "resonance",
];
const TIME_PORTS: &[&str] = &[
    "attack",
    "decay",
    "release",
    "hold",
    "pre_delay",
    "predelay",
    "lookahead",
    "lookahead_ms",
    "haas_ms",
    "time",
    "delay_time",
    "delay",
    "vibrato_delay",
    "glide",
    "portamento",
    "dur",
    "duration",
    "line_dur",
    "line_duration",
    "size",
    "grain_size",
    "timing",
    "spin_up_duration",
    "brake_duration",
    "ratchet_duration",
];
const TIME_EXCLUDED_SUFFIXES: &[&str] = &["_curve", "_keytrack"];
const TIME_SUFFIXES: &[&str] = &[
    "_attack",
    "_decay",
    "_release",
    "_delay",
    "_dur",
    "_duration",
    "_ms",
];
const FREQ_PORTS: &[&str] = &[
    "cutoff",
    "freq",
    "frequency",
    "rate",
    "lfo_rate",
    "vibrato_rate",
    "flutter_rate",
    "wow_rate",
    "tone",
    "brightness",
    "crossover",
    "sidechain_hpf",
    "env_mod",
    "filter_env_amount",
    "pitch",
];
const FREQ_SUFFIXES: &[&str] = &["_freq", "_cutoff", "_rate", "_hpf", "_lpf", "_crossover"];
const DB_PORTS: &[&str] = &[
    "thresh",
    "threshold",
    "ceiling",
    "low",
    "mid",
    "high",
    "max_boost_db",
    "gate_threshold",
    "ducking_threshold",
];
const DB_SUFFIXES: &[&str] = &["_thresh", "_threshold", "_ceiling", "_db"];
const PITCH_PORTS: &[&str] = &[
    "pitch",
    "tune",
    "detune",
    "fine",
    "cents",
    "transpose",
    "pitch_bend",
    "pitch_spray",
    "pitch_drift",
    "pitch_rise",
    "env_mod",
    "filter_env_amount",
];

#[must_use]
fn is_unannotated_dimensionless_param(p_key: &str) -> bool {
    contains_ignore_ascii_case(DIMLESS_PORTS, p_key)
}

#[must_use]
fn is_compatible_unannotated_control_port_unit(
    p_key: &str,
    raw_param: &str,
    expr_unit: ExprUnitKind,
) -> bool {
    match expr_unit {
        ExprUnitKind::Time => {
            !ends_with_any_ignore_ascii_case(raw_param, TIME_EXCLUDED_SUFFIXES)
                && (contains_ignore_ascii_case(TIME_PORTS, raw_param)
                    || ends_with_any_ignore_ascii_case(raw_param, TIME_SUFFIXES))
        }
        ExprUnitKind::Frequency => {
            contains_ignore_ascii_case(FREQ_PORTS, raw_param)
                || starts_with_ignore_ascii_case(raw_param, "crossover")
                || ends_with_any_ignore_ascii_case(raw_param, FREQ_SUFFIXES)
        }
        ExprUnitKind::Decibels => {
            contains_ignore_ascii_case(DB_PORTS, raw_param)
                || contains_ignore_ascii_case(DB_PORTS, p_key)
                || ends_with_any_ignore_ascii_case(raw_param, DB_SUFFIXES)
        }
        ExprUnitKind::PitchInterval => contains_ignore_ascii_case(PITCH_PORTS, raw_param),
        ExprUnitKind::Percentage | ExprUnitKind::Other => true,
    }
}

#[must_use]
pub(super) fn is_unit_compatible_with_param(
    canonical: &str,
    p_key: &str,
    raw_param: &str,
    param_unit: EngineParamUnit,
    def_unit_empty: bool,
    expr_unit: ExprUnitKind,
) -> bool {
    if allows_dual_unit_bridge_conversion(canonical, p_key, raw_param, expr_unit) {
        return true;
    }
    match param_unit {
        EngineParamUnit::Decibels => expr_unit == ExprUnitKind::Decibels,
        EngineParamUnit::Hertz => expr_unit == ExprUnitKind::Frequency,
        EngineParamUnit::Milliseconds | EngineParamUnit::Seconds => expr_unit == ExprUnitKind::Time,
        EngineParamUnit::Semitones => expr_unit == ExprUnitKind::PitchInterval,
        EngineParamUnit::None => {
            if is_unannotated_dimensionless_param(p_key) {
                return false;
            }
            if def_unit_empty {
                is_compatible_unannotated_control_port_unit(p_key, raw_param, expr_unit)
            } else {
                true
            }
        }
        EngineParamUnit::Other => true,
    }
}

#[must_use]
pub(super) fn expected_unit_description(def: &ParameterDefinition) -> String {
    match def.unit_kind() {
        EngineParamUnit::Decibels => format!("decibels ({})", def.unit),
        EngineParamUnit::Hertz => "frequency (hz / khz)".to_string(),
        EngineParamUnit::Milliseconds | EngineParamUnit::Seconds => "time (ms / s)".to_string(),
        EngineParamUnit::Semitones => "semitones (st / semitones)".to_string(),
        EngineParamUnit::None => format!("a unitless number ({}..={})", def.min, def.max),
        EngineParamUnit::Other => format!("unit '{}'", def.unit),
    }
}
