//! Data-driven parameter range, physical unit, sweep-call kwarg, and `.follow(...)` kwarg
//! diagnostics (`SPEC.md` §7, §8.2, §9, §14.4, §20).

use alloc::{
    format,
    string::{String, ToString},
};

use audio_engine::graph::{ParamUnit as EngineParamUnit, ParameterDefinition};
use hashbrown::HashMap;

use super::{
    Environment, Evaluator, Expression, SEVERITY_ERROR, SourceLocation,
    out_of_range::{OutOfRangePolicy, ParamRangeCheck},
};

/// Named arguments accepted by `.follow(...)` / `.drone(...)` (`methods/mod.rs` + `methods/sequencing.rs`).
const FOLLOW_ALLOWED_KWARGS: &[&str] = &["dur", "duration", "vel", "gain", "volume"];

/// Named arguments accepted by `.arp(...)` (`methods/sequencing.rs::eval_seq_arp`).
const ARP_ALLOWED_KWARGS: &[&str] = &[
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
const EUCLID_ALLOWED_KWARGS: &[&str] = &[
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
pub(super) const RANGE_EPSILON: f64 = 1.0e-5;
const MILLISECONDS_PER_SECOND: f64 = 1_000.0;
const HERTZ_PER_KILOHERTZ: f64 = 1_000.0;
const SEMITONES_PER_OCTAVE: f64 = 12.0;
const CENTS_PER_SEMITONE: f64 = 100.0;
const DOTTED_MULTIPLIER: f64 = 1.5;
const TRIPLET_MULTIPLIER: f64 = 2.0 / 3.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ExprUnitKind {
    Frequency,
    Time,
    Decibels,
    PitchInterval,
    Percentage,
    Other,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct LiteralQuantity<'a> {
    pub(super) si_value: f64,
    pub(super) unit: Option<&'a str>,
}

#[must_use]
pub(super) fn classify_unit_suffix(raw: &str) -> Option<ExprUnitKind> {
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
pub(super) fn is_physical_seconds_unit(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "ms" | "s" | "sec" | "secs" | "second" | "seconds"
    )
}

#[must_use]
fn is_reverb_time_unit(raw: &str) -> bool {
    is_physical_seconds_unit(raw)
        || matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "beat" | "beats" | "bar" | "bars"
        )
}

pub(super) const VALID_DRUM_VOICES: &[&str] = &[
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

pub(super) const VALID_VOICE_PRESETS: &[&str] = &[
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

pub(super) const VALID_GROOVE_TAGS: &[&str] = &[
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
    "straight",
    "none",
    "off",
];

pub(super) const VALID_SECTION_TRANSITIONS: &[&str] = &[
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

pub(super) const VIDEO_OUT_SYMBOLIC_TAG_PARAMS: &[&str] = &[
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
pub(super) fn extract_literal_quantity(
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
            let super::RuntimeValue::Number(v) =
                env.get(&format!("{DIAG_QTY_VAL_PREFIX}{name}"))?
            else {
                return None;
            };
            let u_opt = match env.get(&format!("{DIAG_QTY_UNIT_PREFIX}{name}")) {
                Some(super::RuntimeValue::Str(s)) if !s.is_empty() => Some(s.as_str()),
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
pub(super) fn extract_literal_quantity_in_env<'a>(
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

pub(super) fn clear_diag_scalar_quantity(name: &str, env: &mut Environment) {
    env.set(
        format!("{DIAG_QTY_VAL_PREFIX}{name}"),
        super::RuntimeValue::Bool(false),
    );
}

pub(super) fn sync_diag_scalar_quantity_binding(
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
            super::RuntimeValue::Number(raw_val),
        );
        let unit_val = match unit_opt {
            Some(u) => super::RuntimeValue::Str(u),
            None => super::RuntimeValue::Bool(false),
        };
        env.set(format!("{DIAG_QTY_UNIT_PREFIX}{name}"), unit_val);
    } else {
        clear_diag_scalar_quantity(name, env);
    }
}

pub(super) fn seed_diag_scalar_quantities_in_stmts(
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
fn has_sweep_window_kwarg(n_args: &HashMap<String, Expression>) -> bool {
    SWEEP_TRIGGER_KWARGS
        .iter()
        .any(|&kw| n_args.contains_key(kw))
}

#[must_use]
fn is_sweep_control_kwarg(m_low: &str, param_name: &str) -> bool {
    let lower = param_name.trim().to_ascii_lowercase();
    SWEEP_WINDOW_CONTROL_KWARGS.contains(&lower.as_str())
        || (m_low == "lfo" && LFO_CHAIN_EXTRA_KWARGS.contains(&lower.as_str()))
}

#[must_use]
fn resolve_registry_param_key(canonical: &str, param_name: &str) -> String {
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
fn is_unannotated_dimensionless_param(p_key: &str) -> bool {
    const DIMLESS_PORTS: &str = "ratio l_ratio m_ratio h_ratio voices polyphony max_voices pan sustain filter_sustain pitch_sustain q algo mix res resonance";
    let k = p_key.to_ascii_lowercase();
    DIMLESS_PORTS.split_whitespace().any(|w| w == k)
}

#[must_use]
fn is_compatible_unannotated_control_port_unit(
    p_key: &str,
    raw_param: &str,
    expr_unit: ExprUnitKind,
) -> bool {
    const TIME_PORTS: &str = "attack decay release hold pre_delay predelay lookahead lookahead_ms haas_ms time delay_time delay vibrato_delay glide portamento dur duration line_dur line_duration size grain_size timing spin_up_duration brake_duration ratchet_duration";
    const FREQ_PORTS: &str = "cutoff freq frequency rate lfo_rate vibrato_rate flutter_rate wow_rate tone brightness crossover sidechain_hpf env_mod filter_env_amount pitch";
    const DB_PORTS: &str =
        "thresh threshold ceiling low mid high max_boost_db gate_threshold ducking_threshold";
    const PITCH_PORTS: &str = "pitch tune detune fine cents transpose pitch_bend pitch_spray pitch_drift pitch_rise env_mod filter_env_amount";

    let r = raw_param.to_ascii_lowercase();
    let k = p_key.to_ascii_lowercase();
    let in_list = |list: &str, s: &str| list.split_whitespace().any(|w| w == s);
    let has_suffix = |sufs: &[&str]| sufs.iter().any(|suf| r.ends_with(suf));
    match expr_unit {
        ExprUnitKind::Time => {
            !has_suffix(&["_curve", "_keytrack"])
                && (in_list(TIME_PORTS, &r)
                    || has_suffix(&[
                        "_attack",
                        "_decay",
                        "_release",
                        "_delay",
                        "_dur",
                        "_duration",
                        "_ms",
                    ]))
        }
        ExprUnitKind::Frequency => {
            in_list(FREQ_PORTS, &r)
                || r.starts_with("crossover")
                || has_suffix(&["_freq", "_cutoff", "_rate", "_hpf", "_lpf", "_crossover"])
        }
        ExprUnitKind::Decibels => {
            in_list(DB_PORTS, &r)
                || in_list(DB_PORTS, &k)
                || has_suffix(&["_thresh", "_threshold", "_ceiling", "_db"])
        }
        ExprUnitKind::PitchInterval => in_list(PITCH_PORTS, &r),
        ExprUnitKind::Percentage | ExprUnitKind::Other => true,
    }
}

#[must_use]
fn is_unit_compatible_with_param(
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
fn expected_unit_description(def: &ParameterDefinition) -> String {
    match def.unit_kind() {
        EngineParamUnit::Decibels => format!("decibels ({})", def.unit),
        EngineParamUnit::Hertz => "frequency (hz / khz)".to_string(),
        EngineParamUnit::Milliseconds | EngineParamUnit::Seconds => "time (ms / s)".to_string(),
        EngineParamUnit::Semitones => "semitones (st / semitones)".to_string(),
        EngineParamUnit::None => format!("a unitless number ({}..={})", def.min, def.max),
        EngineParamUnit::Other => format!("unit '{}'", def.unit),
    }
}

#[must_use]
fn normalize_param_bounds_module<'a>(callee: &str, canonical: &'a str) -> &'a str {
    let is_sampler_ctor = |s: &str| {
        matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "sample" | "audio" | "audioclip" | "multisample" | "soundfont" | "sfz" | "rompler"
        )
    };
    if is_sampler_ctor(callee) || is_sampler_ctor(canonical) {
        crate::types::constants::MODULE_SAMPLER
    } else {
        canonical
    }
}

#[must_use]
fn is_companion_filtered_generator(canonical: &str) -> bool {
    canonical != crate::types::constants::MODULE_DRUM_MACHINE
        && crate::evaluator::routing_graph::is_generator_module(canonical)
}

#[must_use]
fn is_extended_drive_param(canonical: &str, p_key: &str, raw_param: &str) -> bool {
    let raw_low = raw_param.trim().to_ascii_lowercase();
    (canonical == "LadderFilter" && p_key == "drive")
        || (p_key == "timbre" && matches!(raw_low.as_str(), "drive" | "drv"))
        || (is_companion_filtered_generator(canonical)
            && matches!(raw_low.as_str(), "drive" | "drv"))
}

#[must_use]
fn enforces_registry_range(canonical: &str, p_key: &str, raw_param: &str) -> bool {
    if is_extended_drive_param(canonical, p_key, raw_param) {
        return true;
    }
    let raw_low = raw_param.trim().to_ascii_lowercase();
    if (p_key == "drive" && matches!(raw_low.as_str(), "drive" | "drv"))
        || matches!(p_key, "pwm" | "pw")
        || (canonical == crate::types::constants::MODULE_POLY_SYNTH
            && p_key == "timbre"
            && matches!(raw_low.as_str(), "pw" | "pulse_width" | "width" | "pwm"))
    {
        return true;
    }
    if canonical == audio_engine::modules::names::MODULE_DE_ESSER
        || (canonical == crate::types::constants::MODULE_REVERB
            && matches!(
                p_key,
                "decay" | "rt60" | "size" | "er_level" | "low_rt60_mult"
            ))
        || (canonical == crate::types::constants::MODULE_SAMPLER && p_key == "volume")
        || (canonical == audio_engine::modules::names::MODULE_AMPLIFIER
            && matches!(p_key, "gain" | "pan" | "vol"))
        || p_key == "width"
        || (canonical == audio_engine::modules::names::MODULE_STEREO_IMAGER
            && matches!(p_key, "stereo" | "haas_ms" | "freq_width"))
        || (matches!(
            canonical,
            crate::types::constants::MODULE_POLY_SYNTH | crate::types::constants::MODULE_SYNTH
        ) && matches!(p_key, "cutoff" | "resonance" | "res"))
        || ("LowPass HighPass BandPass Notch LadderFilter ZdfFilter FilterSelection"
            .split_whitespace()
            .any(|m| m == canonical)
            && matches!(
                p_key,
                "cutoff" | "freq" | "resonance" | "res" | "q" | "drive"
            ))
    {
        return true;
    }
    "Compressor Limiter NoiseGate Gate UpwardCompressor MultibandComp MultibandCompressor TruePeakMaximizer"
        .split_whitespace()
        .any(|m| m == canonical)
        && "threshold thresh ceiling ratio l_thresh m_thresh h_thresh l_ratio m_ratio h_ratio"
            .split_whitespace()
            .any(|k| k == p_key)
}

#[must_use]
fn compute_effective_param_bounds(
    callee: &str,
    canonical: &str,
    p_key: &str,
    pn: &str,
    def: &ParameterDefinition,
    qty: LiteralQuantity<'_>,
    enforce_range: bool,
) -> (f64, f64, f64) {
    const MIN_VIBE_DRIVE: f64 = 0.0;
    const MAX_VIBE_DRIVE: f64 = 10.0;
    const MIN_VIBE_STEREO_WIDTH: f64 = 0.0;
    const MAX_VIBE_STEREO_WIDTH: f64 = 3.0;
    const NORM_KNOB_EXCLUSIVE_MIN: f64 = 0.0;
    const NORM_KNOB_EXCLUSIVE_MAX: f64 = 1.0;

    if is_extended_drive_param(canonical, p_key, pn) {
        return (qty.si_value, MIN_VIBE_DRIVE, MAX_VIBE_DRIVE);
    }
    if !enforce_range
        && canonical == audio_engine::modules::names::MODULE_STEREO_IMAGER
        && p_key == "width"
    {
        return (qty.si_value, MIN_VIBE_STEREO_WIDTH, MAX_VIBE_STEREO_WIDTH);
    }
    if !enforce_range
        && callee.eq_ignore_ascii_case("lpf")
        && p_key == "cutoff"
        && qty.si_value > NORM_KNOB_EXCLUSIVE_MIN
        && qty.si_value < NORM_KNOB_EXCLUSIVE_MAX
    {
        return (
            qty.si_value,
            NORM_KNOB_EXCLUSIVE_MIN,
            NORM_KNOB_EXCLUSIVE_MAX,
        );
    }
    let unit_kind_opt = qty.unit.and_then(classify_unit_suffix);
    let si_for_engine = if qty.unit.is_none()
        && p_key.ends_with("_ms")
        && def.unit_kind() == EngineParamUnit::Milliseconds
    {
        qty.si_value / MILLISECONDS_PER_SECOND
    } else if unit_kind_opt == Some(ExprUnitKind::PitchInterval)
        && p_key == "pitch"
        && def.min > 0.0
    {
        2.0_f64.powf(qty.si_value / SEMITONES_PER_OCTAVE)
    } else if canonical == "Waveguide" && pn.eq_ignore_ascii_case("decay") && qty.si_value >= 0.0 {
        crate::audio_engine_bridge::wiring_and_params::scale_waveguide_decay_to_feedback(
            qty.si_value,
        )
    } else if canonical == "ModalSynth"
        && (pn.eq_ignore_ascii_case("decay") || pn.eq_ignore_ascii_case("release"))
        && qty.si_value >= 0.0
    {
        crate::audio_engine_bridge::instrument_params::scale_modal_decay_to_damping(qty.si_value)
    } else {
        qty.si_value
    };
    super::removed_spellings::effective_engine_val_and_bounds(
        canonical,
        p_key,
        def,
        si_for_engine,
        unit_kind_opt == Some(ExprUnitKind::Decibels),
        unit_kind_opt == Some(ExprUnitKind::Frequency),
    )
}

#[must_use]
fn lookup_validated_param_def<'a>(
    canonical: &str,
    pn: &'a str,
    pe: &Expression,
    qty: LiteralQuantity<'_>,
) -> Option<(&'a str, String, ParameterDefinition)> {
    let registry = crate::audio_engine_bridge::module_registry();
    if !registry.is_registered(canonical) {
        return None;
    }
    let mut effective_pn =
        crate::evaluator::positional_args::resolve_reverb_time_decay_key(canonical, pn, pe);
    if effective_pn != "rt60"
        && canonical == crate::types::constants::MODULE_REVERB
        && matches!(
            pn.trim().to_ascii_lowercase().as_str(),
            "decay" | "room" | "room_size"
        )
        && qty.unit.is_some_and(is_reverb_time_unit)
    {
        effective_pn = "rt60";
    }
    let p_key = resolve_registry_param_key(canonical, effective_pn);
    let def = registry
        .get_parameter_definition(canonical, &p_key)
        .or_else(|| {
            let is_drive_arg = matches!(pn.trim().to_ascii_lowercase().as_str(), "drive" | "drv");
            (is_drive_arg && is_companion_filtered_generator(canonical))
                .then(|| registry.get_parameter_definition("LadderFilter", "drive"))
                .flatten()
        })?;
    Some((effective_pn, p_key, def))
}

impl Evaluator {
    #[must_use]
    pub(super) fn has_error_diag_at(&self, loc: &SourceLocation) -> bool {
        let line = loc.line.max(1);
        let col = loc.column.max(1);
        self.diagnostics
            .iter()
            .any(|d| d.severity == SEVERITY_ERROR && d.line == line && d.column == col)
    }

    pub(super) fn validate_sequencing_method_allowlist(
        &mut self,
        method: &str,
        allowed_kwargs: &[&str],
        n_args: &HashMap<String, Expression>,
    ) {
        for (pn, pe) in n_args {
            let pl = pe.location();
            if let Some(replacement) = Self::removed_param_replacement(pn) {
                self.emit_removed_spelling_diag(
                    format!(
                        "RemovedSpelling: parameter '{pn}' is removed per SPEC.md Appendix B; use '{replacement}' instead."
                    ),
                    pl.line,
                    pl.column,
                    replacement.to_string(),
                    format!("use '{replacement}'"),
                );
                continue;
            }
            if !allowed_kwargs
                .iter()
                .any(|&allowed| allowed.eq_ignore_ascii_case(pn))
            {
                let lower = pn.to_ascii_lowercase();
                let sug = allowed_kwargs
                    .iter()
                    .min_by_key(|&&cand| Self::levenshtein_dist(&lower, cand))
                    .copied()
                    .unwrap_or(allowed_kwargs[0]);
                self.emit_strict_diag(
                    format!(
                        "Unrecognized parameter '{pn}' for '.{method}()'; did you mean '{sug}'?"
                    ),
                    pl.line,
                    pl.column,
                    SEVERITY_ERROR,
                    Some(sug.to_string()),
                    None,
                );
            }
        }
    }

    pub(super) fn validate_chain_method_named_args(
        &mut self,
        method: &str,
        args: &[Expression],
        n_args: Option<&HashMap<String, Expression>>,
        call_loc: &SourceLocation,
        env: &Environment,
    ) {
        let m_low_owned = method.to_ascii_lowercase();
        let m_low = m_low_owned.as_str();
        if matches!(m_low, "follow" | "drone") {
            if let Some(map) = n_args {
                self.validate_sequencing_method_allowlist(method, FOLLOW_ALLOWED_KWARGS, map);
            }
            return;
        }
        if m_low == "arp" {
            if let Some(map) = n_args {
                self.validate_sequencing_method_allowlist(method, ARP_ALLOWED_KWARGS, map);
            }
            return;
        }
        if matches!(m_low, "euclid" | "euclidean") {
            if let Some(map) = n_args {
                self.validate_sequencing_method_allowlist(method, EUCLID_ALLOWED_KWARGS, map);
            }
            return;
        }
        if m_low == "play" {
            if let Some(map) = n_args
                && let Some(Expression::StringLiteral { value, .. }) = args.first()
                && crate::evaluator::audio_tracks::is_audio_file_path(value)
            {
                self.validate_audio_clip_play_kwargs(map, env);
            }
            return;
        }
        if matches!(m_low, "chord" | "chords" | "step" | "steps") {
            return;
        }
        let (method_eff, m_low_eff) = if m_low == "wid" {
            ("width", "width")
        } else {
            (method, m_low)
        };
        if !crate::audio_engine_bridge::is_known_audio_module(m_low_eff) {
            self.try_validate_fx_preset_chain_call(method, args, n_args, call_loc, env);
            return;
        }
        let canonical = crate::audio_engine_bridge::resolve_canonical_module(method_eff);
        let is_sweep_call = n_args.is_some_and(has_sweep_window_kwarg);
        if !is_sweep_call && !args.is_empty() {
            let start_offset = Self::positional_start_offset_for_chain_method(&canonical, args);
            let order = crate::audio_engine_bridge::module_registry()
                .get_call_positional_parameters(&canonical, method_eff);
            for (pos_idx, pos_arg) in args.iter().skip(start_offset).enumerate() {
                if !matches!(pos_arg, Expression::Sweep { .. })
                    && let Some(param_name) = order.get(pos_idx)
                {
                    if matches!(
                        pos_arg,
                        Expression::Choose { .. }
                            | Expression::Identifier { .. }
                            | Expression::UnaryExpression { .. }
                    ) {
                        self.validate_single_param_unit_and_range_in_env(
                            method_eff, &canonical, param_name, pos_arg, env,
                        );
                    } else {
                        self.validate_single_param_unit_and_range(
                            method_eff, &canonical, param_name, pos_arg,
                        );
                    }
                }
            }
        }
        let Some(map) = n_args else {
            return;
        };
        if is_sweep_call {
            let mut filtered: HashMap<String, Expression> = HashMap::new();
            for (k, v) in map {
                if !is_sweep_control_kwarg(m_low_eff, k) {
                    filtered.insert(k.clone(), v.clone());
                }
            }
            if !filtered.is_empty() {
                self.validate_module_named_args(method_eff, &filtered, env);
            }
        } else {
            self.validate_module_named_args(method_eff, map, env);
        }
    }

    pub(crate) fn validate_single_param_unit_and_range_opts_in_env(
        &mut self,
        callee: &str,
        canonical: &str,
        pn: &str,
        pe: &Expression,
        enforce_range: bool,
        env: Option<&super::Environment>,
    ) {
        let canonical = normalize_param_bounds_module(callee, canonical);
        if self.try_validate_stochastic_param_bounds_in_env(
            callee,
            canonical,
            pn,
            pe,
            enforce_range,
            env,
        ) {
            return;
        }
        let Some(qty) = extract_literal_quantity_in_env(pe, self.beats_per_bar, env) else {
            return;
        };
        if callee.eq_ignore_ascii_case("Voice")
            || canonical.eq_ignore_ascii_case("Voice")
            || canonical.eq_ignore_ascii_case("Vocal")
        {
            self.validate_voice_literal_unit_and_range(pn, pe.location(), qty);
            return;
        }
        if canonical.eq_ignore_ascii_case("PitchLock")
            && self.validate_pitch_lock_literal_unit_and_range(pn, pe.location(), qty)
        {
            return;
        }
        if canonical == crate::types::constants::MODULE_DRUM_MACHINE {
            self.validate_drum_literal_unit_and_range(callee, pn, pe.location(), qty);
            return;
        }
        let Some((effective_pn, p_key, def)) = lookup_validated_param_def(canonical, pn, pe, qty)
        else {
            return;
        };
        let loc = pe.location();
        if let Some(raw_unit) = qty.unit {
            let expr_kind = classify_unit_suffix(raw_unit).unwrap_or(ExprUnitKind::Other);
            if !is_unit_compatible_with_param(
                canonical,
                &p_key,
                effective_pn,
                def.unit_kind(),
                def.unit.is_empty(),
                expr_kind,
            ) {
                let expected = expected_unit_description(&def);
                let msg = format!(
                    "Parameter '{pn}' on '{callee}' expects {expected}, got unit '{raw_unit}'."
                );
                self.emit_strict_diag(msg, loc.line, loc.column, SEVERITY_ERROR, None, None);
                return;
            }
        }
        if self.has_error_diag_at(loc) {
            return;
        }
        let policy = if enforce_range || enforces_registry_range(canonical, &p_key, pn) {
            OutOfRangePolicy::Reject
        } else {
            OutOfRangePolicy::WarnClamped
        };
        let (engine_val, min, max) = compute_effective_param_bounds(
            callee,
            canonical,
            &p_key,
            effective_pn,
            &def,
            qty,
            enforce_range,
        );
        self.report_out_of_range_param(
            &ParamRangeCheck {
                callee,
                param: pn,
                engine_val,
                min,
                max,
                unit: &def.unit,
                loc,
            },
            policy,
        );
    }
}
