//! Data-driven parameter range, physical unit, sweep-call kwarg, and `.follow(...)` kwarg
//! diagnostics (`SPEC.md` §7, §8.2, §9, §14.4, §20).

mod units_and_si;

use alloc::{
    format,
    string::{String, ToString},
};

use audio_engine::graph::{ParamUnit as EngineParamUnit, ParameterDefinition};
use hashbrown::HashMap;
use units_and_si::{
    ARP_ALLOWED_KWARGS, EUCLID_ALLOWED_KWARGS, FOLLOW_ALLOWED_KWARGS, MILLISECONDS_PER_SECOND,
    SEMITONES_PER_OCTAVE, expected_unit_description, has_sweep_window_kwarg, is_reverb_time_unit,
    is_sweep_control_kwarg, is_unit_compatible_with_param, resolve_registry_param_key,
};
pub(super) use units_and_si::{
    ExprUnitKind, LiteralQuantity, RANGE_EPSILON, VALID_DRUM_VOICES, VALID_GROOVE_TAGS,
    VALID_SECTION_TRANSITIONS, VALID_VOICE_PRESETS, VIDEO_OUT_SYMBOLIC_TAG_PARAMS,
    classify_unit_suffix, clear_diag_scalar_quantity, extract_literal_quantity,
    extract_literal_quantity_in_env, is_physical_seconds_unit,
    seed_diag_scalar_quantities_in_stmts, sync_diag_scalar_quantity_binding,
};

use super::{
    Environment, Evaluator, Expression, SEVERITY_ERROR, SourceLocation,
    out_of_range::{OutOfRangePolicy, ParamRangeCheck},
};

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

const FILTER_RANGE_ENFORCED_MODULES: &[&str] = &[
    "LowPass",
    "HighPass",
    "BandPass",
    "Notch",
    "LadderFilter",
    "ZdfFilter",
    "FilterSelection",
];
const DYNAMICS_RANGE_ENFORCED_MODULES: &[&str] = &[
    "Compressor",
    "Limiter",
    "NoiseGate",
    "Gate",
    "UpwardCompressor",
    "MultibandComp",
    "MultibandCompressor",
    "TruePeakMaximizer",
];
const DYNAMICS_RANGE_ENFORCED_PARAMS: &[&str] = &[
    "threshold",
    "thresh",
    "ceiling",
    "ratio",
    "l_thresh",
    "m_thresh",
    "h_thresh",
    "l_ratio",
    "m_ratio",
    "h_ratio",
];
const DRIVE_PARAM_ALIASES: &[&str] = &["drive", "drv"];
const PULSE_WIDTH_PARAM_ALIASES: &[&str] = &["pw", "pulse_width", "width", "pwm"];

#[must_use]
fn is_extended_drive_param(canonical: &str, p_key: &str, raw_param: &str) -> bool {
    let raw_trimmed = raw_param.trim();
    let is_drive = units_and_si::contains_ignore_ascii_case(DRIVE_PARAM_ALIASES, raw_trimmed);
    (canonical == "LadderFilter" && p_key == "drive")
        || (p_key == "timbre" && is_drive)
        || (is_companion_filtered_generator(canonical) && is_drive)
}

#[must_use]
fn enforces_registry_range(canonical: &str, p_key: &str, raw_param: &str) -> bool {
    if is_extended_drive_param(canonical, p_key, raw_param) {
        return true;
    }
    let raw_trimmed = raw_param.trim();
    if (p_key == "drive"
        && units_and_si::contains_ignore_ascii_case(DRIVE_PARAM_ALIASES, raw_trimmed))
        || matches!(p_key, "pwm" | "pw")
        || (canonical == crate::types::constants::MODULE_POLY_SYNTH
            && p_key == "timbre"
            && units_and_si::contains_ignore_ascii_case(PULSE_WIDTH_PARAM_ALIASES, raw_trimmed))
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
        || (FILTER_RANGE_ENFORCED_MODULES.contains(&canonical)
            && matches!(
                p_key,
                "cutoff" | "freq" | "resonance" | "res" | "q" | "drive"
            ))
    {
        return true;
    }
    DYNAMICS_RANGE_ENFORCED_MODULES.contains(&canonical)
        && DYNAMICS_RANGE_ENFORCED_PARAMS.contains(&p_key)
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
