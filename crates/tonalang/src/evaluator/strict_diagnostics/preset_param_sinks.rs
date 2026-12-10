//! Positional constructor argument validation, `preset` formal-parameter sink bounds
//! validation (`R56-F01`, `R56-F05`), `Voice` symbolic tag checks, and sweep ramp diagnostics.

use alloc::{
    borrow::Cow,
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use super::{Environment, Evaluator, Expression, RuntimeValue, SEVERITY_ERROR, SourceLocation};
use crate::types::{FxStep, PresetBody, Statement};

const MAX_PRESET_SINK_DEPTH: usize = 6;

pub(super) struct CtorCallDiag<'a> {
    pub callee: Cow<'a, str>,
    pub args: &'a [Expression],
    pub named_args: Option<&'a HashMap<String, Expression>>,
    pub loc: &'a SourceLocation,
}

#[must_use]
fn effective_filter_drive_canonical<'a>(canonical: &'a str, param_name: &str) -> &'a str {
    if matches!(
        canonical,
        crate::types::constants::MODULE_LOW_PASS | crate::types::constants::MODULE_HIGH_PASS
    ) && matches!(
        param_name.trim().to_ascii_lowercase().as_str(),
        "drv" | "drive"
    ) {
        crate::types::constants::MODULE_LADDER_FILTER
    } else {
        canonical
    }
}

struct FxPresetSig<'a> {
    formals: Vec<String>,
    defaults: Option<&'a HashMap<String, Expression>>,
    body_steps: &'a [FxStep],
}

#[must_use]
fn extract_fx_preset_signature(steps: &[FxStep]) -> FxPresetSig<'_> {
    if let Some(header) = steps.first()
        && header.method == "__preset_params__"
    {
        let formals = header
            .args
            .iter()
            .filter_map(|a| match a {
                Expression::StringLiteral { value, .. } => Some(value.clone()),
                _ => None,
            })
            .collect();
        FxPresetSig {
            formals,
            defaults: Some(&header.named_args),
            body_steps: &steps[1..],
        }
    } else {
        FxPresetSig {
            formals: Vec::new(),
            defaults: None,
            body_steps: steps,
        }
    }
}

const FORMAL_SHORTHAND_PAIRS: &[(&str, &str)] = &[
    ("damp", "damping"),
    ("drv", "drive"),
    ("fb", "feedback"),
    ("wid", "width"),
    ("cut", "cutoff"),
    ("res", "resonance"),
    ("thresh", "threshold"),
    ("room", "room_size"),
    ("vol", "volume"),
];

#[must_use]
fn shorthand_alt_key(caller_key_lower: &str) -> Option<&'static str> {
    for &(short, full) in FORMAL_SHORTHAND_PAIRS {
        if caller_key_lower == short {
            return Some(full);
        }
        if caller_key_lower == full {
            return Some(short);
        }
    }
    None
}

#[must_use]
pub fn resolve_fx_preset_formal_name<'a>(
    formal_params: &'a [String],
    caller_key: &str,
) -> Option<&'a str> {
    if let Some(exact) = formal_params
        .iter()
        .find(|f| f.eq_ignore_ascii_case(caller_key))
    {
        return Some(exact.as_str());
    }
    let k_low = caller_key.trim().to_ascii_lowercase();
    let target = shorthand_alt_key(&k_low)?;
    formal_params
        .iter()
        .find(|f| f.eq_ignore_ascii_case(target))
        .map(String::as_str)
}

#[must_use]
pub fn resolve_synth_preset_formal_name<'a>(
    formal_params: &'a [(String, Option<Expression>)],
    caller_key: &str,
) -> Option<&'a str> {
    if let Some((exact, _)) = formal_params
        .iter()
        .find(|(f, _)| f.eq_ignore_ascii_case(caller_key))
    {
        return Some(exact.as_str());
    }
    let k_low = caller_key.trim().to_ascii_lowercase();
    let target = shorthand_alt_key(&k_low)?;
    formal_params
        .iter()
        .find(|(f, _)| f.eq_ignore_ascii_case(target))
        .map(|(f, _)| f.as_str())
}

#[must_use]
fn is_synth_waveform_arg(arg: &Expression, env: &Environment) -> bool {
    match arg {
        Expression::Identifier { name, .. } => {
            env.get(name.as_str()).is_none() && crate::theory::parse_note(name.as_str()).is_none()
        }
        Expression::SymbolTag { tag, .. } => {
            crate::theory::parse_note(tag.trim_start_matches(['#', ':'])).is_none()
        }
        Expression::StringLiteral { value, .. } => {
            crate::theory::parse_note(value.as_str()).is_none() && value.parse::<f64>().is_err()
        }
        _ => false,
    }
}

impl Evaluator {
    #[must_use]
    pub(super) fn positional_start_offset_for_chain_method(
        canonical: &str,
        args: &[Expression],
    ) -> usize {
        let leading_variant = usize::from(
            (canonical == "PitchLock"
                && matches!(
                    args.first(),
                    Some(Expression::SymbolTag { .. } | Expression::StringLiteral { .. })
                ))
                || (canonical == "Vocoder"
                    && matches!(args.first(), Some(Expression::Identifier { .. }))),
        );
        let remaining = args.get(leading_variant..).unwrap_or(&[]);
        let enum_offset = usize::from(
            (crate::evaluator::positional_args::leading_enum_param_for_module(canonical).is_some()
                || canonical == "Lfo")
                && matches!(remaining.first(), Some(Expression::SymbolTag { .. })),
        );
        leading_variant + enum_offset
    }

    #[must_use]
    pub(super) fn positional_start_offset_for_audio_ctor(
        callee: &str,
        canonical: &str,
        args: &[Expression],
        env: &Environment,
    ) -> Option<usize> {
        let c_low = callee.trim().to_ascii_lowercase();
        if crate::evaluator::declarations_and_pipes::is_polysynth_archetype_callee(&c_low)
            || matches!(
                c_low.as_str(),
                "voice"
                    | "sample"
                    | "sampler"
                    | "multisample"
                    | "soundfont"
                    | "sfz"
                    | "rompler"
                    | "granular"
                    | "wavetable"
                    | "audioclip"
                    | "audio"
                    | "bus"
                    | "layer"
                    | "plugin"
                    | "vst3"
                    | "vst"
                    | "clap"
                    | "au"
                    | "lv2"
                    | "sandboxedvst3"
                    | "sandboxed_vst3"
                    | "vst3_plugin"
                    | "vst3plugin"
                    | "clap_plugin"
                    | "clapplugin"
                    | "clap_host"
                    | "looper"
                    | "oscout"
                    | "osc_out"
                    | "dmxout"
                    | "dmx_out"
                    | "netdsp"
                    | "net_dsp"
                    | "shmout"
                    | "shm_out"
                    | "midioutput"
                    | "midi_output"
            )
        {
            return None;
        }
        let registry = crate::audio_engine_bridge::module_registry();
        if !registry.is_registered(canonical) {
            return None;
        }
        let selects_variant = matches!(
            c_low.as_str(),
            "drum"
                | "kick"
                | "snare"
                | "clap"
                | "hat"
                | "hats"
                | "perc"
                | "ride"
                | "videoout"
                | "video_out"
        ) || registry.get_leading_argument(canonical)
            != audio_engine::graph::LeadingArgument::None
            || (canonical == "PitchLock"
                && matches!(
                    args.first(),
                    Some(Expression::SymbolTag { .. } | Expression::StringLiteral { .. })
                ))
            || (canonical == "Vocoder"
                && matches!(args.first(), Some(Expression::Identifier { .. })));
        let leading_variant = usize::from(selects_variant);
        let remaining = args.get(leading_variant..).unwrap_or(&[]);
        let has_leading_wf_or_enum = (matches!(
            canonical,
            crate::types::constants::MODULE_SYNTH
                | crate::types::constants::MODULE_POLY_SYNTH
                | crate::types::constants::MODULE_OSCILLATOR
                | "Lfo"
                | "Noise"
        ) && remaining
            .first()
            .is_some_and(|first| is_synth_waveform_arg(first, env)))
            || (crate::evaluator::positional_args::leading_enum_param_for_module(canonical)
                .is_some()
                && matches!(remaining.first(), Some(Expression::SymbolTag { .. })));
        Some(leading_variant + usize::from(has_leading_wf_or_enum))
    }

    pub(super) fn validate_synth_def_call_signature(
        &mut self,
        call: &CtorCallDiag<'_>,
        env: &Environment,
    ) -> bool {
        let Some(((formal_params, _), _)) = Self::resolve_synth_def_with_env(&call.callee, env)
        else {
            return false;
        };
        let formal_names: Vec<String> = formal_params.iter().map(|(n, _)| n.clone()).collect();
        if call.args.len() > formal_params.len() {
            let extra_loc = call.args[formal_params.len()].location();
            self.emit_strict_diag(
                format!(
                    "Too many positional arguments for preset '{}': expected at most {}, got {}.",
                    call.callee,
                    formal_params.len(),
                    call.args.len()
                ),
                extra_loc.line,
                extra_loc.column,
                SEVERITY_ERROR,
                None,
                None,
            );
        }
        for (idx, pos_arg) in call.args.iter().take(formal_params.len()).enumerate() {
            self.validate_preset_formal_arg(&call.callee, &formal_names[idx], pos_arg, env);
        }
        if let Some(n_args) = call.named_args {
            let mut seen_formals: hashbrown::HashSet<&str> = hashbrown::HashSet::new();
            for (pn, pe) in n_args {
                if let Some(matched) = resolve_fx_preset_formal_name(&formal_names, pn) {
                    let pl = pe.location();
                    if let Some(idx) = formal_names.iter().position(|f| f == matched)
                        && idx < call.args.len()
                    {
                        self.emit_strict_diag(
                            format!(
                                "Parameter '{matched}' of preset '{}' is given both positionally and by name ('{pn}').",
                                call.callee
                            ),
                            pl.line,
                            pl.column,
                            SEVERITY_ERROR,
                            None,
                            None,
                        );
                    } else if !seen_formals.insert(matched) {
                        self.emit_strict_diag(
                            format!(
                                "Duplicate argument for parameter '{matched}' of preset '{}' ('{pn}').",
                                call.callee
                            ),
                            pl.line,
                            pl.column,
                            SEVERITY_ERROR,
                            None,
                            None,
                        );
                    }
                }
            }
        }
        for (formal_name, default_opt) in formal_params.iter().skip(call.args.len()) {
            if default_opt.is_none() {
                let provided_by_name = call.named_args.is_some_and(|n_args| {
                    n_args.keys().any(|k| {
                        resolve_fx_preset_formal_name(&formal_names, k)
                            == Some(formal_name.as_str())
                    })
                });
                if !provided_by_name {
                    self.emit_strict_diag(
                        format!(
                            "Missing required parameter '{formal_name}' for preset '{}'.",
                            call.callee
                        ),
                        call.loc.line,
                        call.loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                }
            }
        }
        true
    }

    pub(super) fn validate_ctor_positional_args(
        &mut self,
        callee: &str,
        args: &[Expression],
        env: &Environment,
    ) {
        if args.is_empty() {
            return;
        }
        if Self::resolve_synth_def_with_env(callee, env).is_some() {
            return;
        }
        if !crate::audio_engine_bridge::is_known_audio_module(callee) {
            return;
        }
        let canonical = Self::resolve_canonical_module_in_env(callee, env);
        let Some(offset) =
            Self::positional_start_offset_for_audio_ctor(callee, &canonical, args, env)
        else {
            return;
        };
        let order = crate::audio_engine_bridge::module_registry()
            .get_call_positional_parameters(&canonical, callee);
        for (pos_idx, pos_arg) in args.iter().skip(offset).enumerate() {
            if !matches!(pos_arg, Expression::Sweep { .. })
                && let Some(param_name) = order.get(pos_idx)
            {
                let eff_canon = effective_filter_drive_canonical(&canonical, param_name);
                self.validate_single_param_unit_and_range_in_env(
                    callee, eff_canon, param_name, pos_arg, env,
                );
            }
        }
    }

    pub(super) fn validate_preset_formal_arg(
        &mut self,
        callee: &str,
        param_name: &str,
        arg_expr: &Expression,
        env: &Environment,
    ) {
        let sinks = Self::collect_preset_formal_sinks_for_callee(
            callee,
            param_name,
            env,
            env,
            MAX_PRESET_SINK_DEPTH,
        );
        for (sink_callee, sink_canon, sink_param) in sinks {
            self.validate_single_named_tag_or_symbolic_arg_in_env(
                &sink_callee,
                &sink_canon,
                &sink_param,
                arg_expr,
                None,
                Some(env),
            );
            self.validate_single_param_unit_and_range_in_env(
                &sink_callee,
                &sink_canon,
                &sink_param,
                arg_expr,
                env,
            );
        }
    }

    #[must_use]
    fn collect_preset_formal_sinks_for_callee(
        callee: &str,
        param_name: &str,
        cur_env: &Environment,
        root_env: &Environment,
        depth_left: usize,
    ) -> Vec<(String, String, String)> {
        if depth_left == 0 {
            return Vec::new();
        }
        let resolved = Self::resolve_synth_def_with_env(callee, cur_env)
            .or_else(|| Self::resolve_synth_def_in_modules_with_env(callee, root_env));
        let Some(((formal_params, body), def_lex_env)) = resolved else {
            return Vec::new();
        };
        let Some(exact_formal) = resolve_synth_preset_formal_name(formal_params, param_name) else {
            return Vec::new();
        };
        let mut p_env = def_lex_env
            .unwrap_or(cur_env)
            .child_scope_with_capacity(formal_params.len());
        for (f, _) in formal_params {
            p_env.set(f.clone(), RuntimeValue::Bool(true));
        }
        let mut sinks = Vec::new();
        for stmt in body {
            match stmt {
                Statement::ExpressionStatement { expression, .. }
                | Statement::Declaration {
                    init: Some(expression),
                    ..
                }
                | Statement::Return {
                    value: Some(expression),
                    ..
                } => {
                    Self::collect_formal_sinks_in_expr(
                        expression,
                        exact_formal,
                        &p_env,
                        root_env,
                        depth_left,
                        &mut sinks,
                    );
                }
                _ => {}
            }
        }
        sinks
    }

    fn collect_formal_sinks_in_expr(
        expr: &Expression,
        formal_name: &str,
        env: &Environment,
        root_env: &Environment,
        depth_left: usize,
        out: &mut Vec<(String, String, String)>,
    ) {
        if depth_left == 0 {
            return;
        }
        if let Expression::MethodCall {
            object,
            method,
            args,
            named_args,
            ..
        } = expr
            && !Self::is_module_qualified_call(expr, env)
        {
            Self::collect_formal_sinks_in_expr(object, formal_name, env, root_env, depth_left, out);
            Self::collect_formal_sinks_in_chain_call_with_env(
                method,
                args,
                named_args.as_ref(),
                formal_name,
                env,
                depth_left,
                out,
            );
            return;
        }
        if let Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } = expr
            && matches!(operator.as_str(), ">" | "<~" | "<+>")
        {
            Self::collect_formal_sinks_in_expr(left, formal_name, env, root_env, depth_left, out);
            Self::collect_formal_sinks_in_expr(right, formal_name, env, root_env, depth_left, out);
            return;
        }
        let Some(call) = Self::root_ctor_call_full_in_env(expr, env) else {
            return;
        };
        Self::collect_formal_sinks_in_ctor_call(&call, formal_name, env, root_env, depth_left, out);
    }

    fn collect_formal_sinks_in_ctor_call(
        call: &CtorCallDiag<'_>,
        formal_name: &str,
        env: &Environment,
        root_env: &Environment,
        depth_left: usize,
        out: &mut Vec<(String, String, String)>,
    ) {
        if let Some(((inner_params, _), _)) = Self::resolve_synth_def_with_env(&call.callee, env)
            .or_else(|| Self::resolve_synth_def_in_modules_with_env(&call.callee, root_env))
        {
            for (idx, a) in call.args.iter().enumerate() {
                if matches!(a, Expression::Identifier { name, .. } if name.as_str() == formal_name)
                    && let Some((inner_f, _)) = inner_params.get(idx)
                {
                    out.extend(Self::collect_preset_formal_sinks_for_callee(
                        &call.callee,
                        inner_f,
                        env,
                        root_env,
                        depth_left - 1,
                    ));
                }
            }
            if let Some(n_args) = call.named_args {
                for (pn, pe) in n_args {
                    if matches!(pe, Expression::Identifier { name, .. } if name.as_str() == formal_name)
                    {
                        out.extend(Self::collect_preset_formal_sinks_for_callee(
                            &call.callee,
                            pn,
                            env,
                            root_env,
                            depth_left - 1,
                        ));
                    }
                }
            }
            return;
        }
        if !crate::audio_engine_bridge::is_known_audio_module(&call.callee)
            && !matches!(
                call.callee.to_ascii_lowercase().as_str(),
                "voice" | "sample" | "audio"
            )
        {
            return;
        }
        let canon = Self::resolve_canonical_module_in_env(&call.callee, env);
        if let Some(offset) =
            Self::positional_start_offset_for_audio_ctor(&call.callee, &canon, call.args, env)
        {
            let order = crate::audio_engine_bridge::module_registry()
                .get_call_positional_parameters(&canon, &call.callee);
            for (idx, a) in call.args.iter().skip(offset).enumerate() {
                if matches!(a, Expression::Identifier { name, .. } if name.as_str() == formal_name)
                    && let Some(pn) = order.get(idx)
                {
                    let eff = effective_filter_drive_canonical(&canon, pn);
                    out.push((call.callee.to_string(), eff.to_string(), pn.clone()));
                }
            }
        }
        if let Some(n_args) = call.named_args {
            for (pn, pe) in n_args {
                if matches!(pe, Expression::Identifier { name, .. } if name.as_str() == formal_name)
                {
                    let leaf = if canon == crate::types::constants::MODULE_DRUM_MACHINE {
                        pn.split_once('.').map_or(pn.as_str(), |(_, sub)| sub)
                    } else {
                        pn.as_str()
                    };
                    let eff = effective_filter_drive_canonical(&canon, leaf);
                    out.push((call.callee.to_string(), eff.to_string(), leaf.to_string()));
                }
            }
        }
    }

    fn collect_formal_sinks_in_chain_call(
        method: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        formal_name: &str,
        out: &mut Vec<(String, String, String)>,
    ) {
        let method_eff = if method.eq_ignore_ascii_case("wid") {
            "width"
        } else {
            method
        };
        let m_low = method_eff.to_ascii_lowercase();
        if !crate::audio_engine_bridge::is_known_audio_module(&m_low) {
            return;
        }
        let m_canon = crate::audio_engine_bridge::resolve_canonical_module(method_eff);
        let offset = Self::positional_start_offset_for_chain_method(&m_canon, args);
        let order = crate::audio_engine_bridge::module_registry()
            .get_call_positional_parameters(&m_canon, method_eff);
        for (idx, a) in args.iter().skip(offset).enumerate() {
            if matches!(a, Expression::Identifier { name, .. } if name.as_str() == formal_name)
                && let Some(pn) = order.get(idx)
            {
                let eff = effective_filter_drive_canonical(&m_canon, pn);
                out.push((method_eff.to_string(), eff.to_string(), pn.clone()));
            }
        }
        if let Some(n_args) = named_args {
            for (pn, pe) in n_args {
                if matches!(pe, Expression::Identifier { name, .. } if name.as_str() == formal_name)
                {
                    let eff = effective_filter_drive_canonical(&m_canon, pn);
                    out.push((method_eff.to_string(), eff.to_string(), pn.clone()));
                }
            }
        }
    }

    fn collect_formal_sinks_in_fragment_steps(
        steps: &[FxStep],
        formal_name: &str,
        env: &Environment,
        depth_left: usize,
        out: &mut Vec<(String, String, String)>,
    ) {
        if depth_left == 0 {
            return;
        }
        for step in steps {
            Self::collect_formal_sinks_in_chain_call_with_env(
                &step.method,
                &step.args,
                Some(&step.named_args),
                formal_name,
                env,
                depth_left,
                out,
            );
        }
    }

    fn collect_formal_sinks_in_chain_call_with_env(
        method: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        formal_name: &str,
        env: &Environment,
        depth_left: usize,
        out: &mut Vec<(String, String, String)>,
    ) {
        let method_eff = if method.eq_ignore_ascii_case("wid") {
            "width"
        } else {
            method
        };
        let m_low = method_eff.to_ascii_lowercase();
        if !crate::audio_engine_bridge::is_known_audio_module(&m_low) {
            if depth_left > 1
                && let Some(RuntimeValue::FxPreset { steps, .. }) = env
                    .get(&format!("__fx_preset__{method}"))
                    .or_else(|| env.get(method))
            {
                let sig = extract_fx_preset_signature(steps);
                for (idx, a) in args.iter().enumerate() {
                    if matches!(a, Expression::Identifier { name, .. } if name.as_str() == formal_name)
                        && let Some(inner_f) = sig.formals.get(idx)
                    {
                        Self::collect_formal_sinks_in_fragment_steps(
                            sig.body_steps,
                            inner_f,
                            env,
                            depth_left - 1,
                            out,
                        );
                    }
                }
                if let Some(n_args) = named_args {
                    for (pn, pe) in n_args {
                        if matches!(pe, Expression::Identifier { name, .. } if name.as_str() == formal_name)
                            && let Some(inner_f) = resolve_fx_preset_formal_name(&sig.formals, pn)
                        {
                            Self::collect_formal_sinks_in_fragment_steps(
                                sig.body_steps,
                                inner_f,
                                env,
                                depth_left - 1,
                                out,
                            );
                        }
                    }
                }
            }
            return;
        }
        Self::collect_formal_sinks_in_chain_call(method, args, named_args, formal_name, out);
    }

    pub(super) fn try_validate_fx_preset_chain_call(
        &mut self,
        method: &str,
        args: &[Expression],
        n_args: Option<&HashMap<String, Expression>>,
        call_loc: &SourceLocation,
        env: &Environment,
    ) {
        let Some(RuntimeValue::FxPreset { steps, .. }) = env
            .get(&format!("__fx_preset__{method}"))
            .or_else(|| env.get(method))
        else {
            return;
        };
        let sig = extract_fx_preset_signature(steps);
        if args.len() > sig.formals.len() {
            let extra_loc = args[sig.formals.len()].location();
            self.emit_strict_diag(
                format!(
                    "Too many positional arguments for preset '.{method}()': expected at most {}, got {}.",
                    sig.formals.len(),
                    args.len()
                ),
                extra_loc.line,
                extra_loc.column,
                SEVERITY_ERROR,
                None,
                None,
            );
        }
        for (idx, pos_arg) in args.iter().take(sig.formals.len()).enumerate() {
            self.validate_fx_preset_bound_arg(&sig.formals[idx], pos_arg, sig.body_steps, env);
        }
        let provided_by_name =
            self.validate_fx_preset_named_kwargs(method, args.len(), n_args, &sig, env);
        for formal_name in sig.formals.iter().skip(args.len()) {
            let has_default = sig
                .defaults
                .is_some_and(|defs| defs.contains_key(formal_name));
            if !has_default && !provided_by_name.iter().any(|p| p == formal_name) {
                self.emit_strict_diag(
                    format!("Missing required parameter '{formal_name}' for preset '.{method}()'."),
                    call_loc.line,
                    call_loc.column,
                    SEVERITY_ERROR,
                    None,
                    None,
                );
            }
        }
    }

    fn validate_fx_preset_named_kwargs(
        &mut self,
        method: &str,
        pos_len: usize,
        n_args: Option<&HashMap<String, Expression>>,
        sig: &FxPresetSig<'_>,
        env: &Environment,
    ) -> Vec<String> {
        let Some(map) = n_args else {
            return Vec::new();
        };
        let mut provided = Vec::with_capacity(map.len());
        let mut seen_formals: hashbrown::HashSet<&str> = hashbrown::HashSet::new();
        for (pn, pe) in map {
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
            if let Some(matched_formal) = resolve_fx_preset_formal_name(&sig.formals, pn) {
                provided.push(matched_formal.to_string());
                if sig
                    .formals
                    .iter()
                    .position(|f| f == matched_formal)
                    .is_some_and(|idx| idx < pos_len)
                {
                    self.emit_strict_diag(
                        format!(
                            "Parameter '{matched_formal}' of preset '.{method}()' is given both positionally and by name ('{pn}')."
                        ),
                        pl.line,
                        pl.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                } else if !seen_formals.insert(matched_formal) {
                    self.emit_strict_diag(
                        format!(
                            "Duplicate argument for parameter '{matched_formal}' of preset '.{method}()' ('{pn}')."
                        ),
                        pl.line,
                        pl.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                }
                self.validate_fx_preset_bound_arg(matched_formal, pe, sig.body_steps, env);
            } else {
                let lower = pn.to_ascii_lowercase();
                let sug = sig
                    .formals
                    .iter()
                    .min_by_key(|cand| Self::levenshtein_dist(&lower, &cand.to_ascii_lowercase()))
                    .cloned();
                let msg = match &sug {
                    Some(s) => format!(
                        "Unrecognized parameter '{pn}' for preset '.{method}()'; did you mean '{s}'?"
                    ),
                    None => format!("Preset '.{method}()' takes no named parameter '{pn}'."),
                };
                self.emit_strict_diag(msg, pl.line, pl.column, SEVERITY_ERROR, sug, None);
            }
        }
        provided
    }

    fn validate_fx_preset_bound_arg(
        &mut self,
        formal_name: &str,
        arg_expr: &Expression,
        body_steps: &[FxStep],
        env: &Environment,
    ) {
        let mut sinks = Vec::new();
        Self::collect_formal_sinks_in_fragment_steps(
            body_steps,
            formal_name,
            env,
            MAX_PRESET_SINK_DEPTH,
            &mut sinks,
        );
        for (sink_callee, sink_canon, sink_param) in sinks {
            self.validate_single_named_tag_or_symbolic_arg_in_env(
                &sink_callee,
                &sink_canon,
                &sink_param,
                arg_expr,
                None,
                Some(env),
            );
            self.validate_single_param_unit_and_range_in_env(
                &sink_callee,
                &sink_canon,
                &sink_param,
                arg_expr,
                env,
            );
        }
    }

    pub(super) fn validate_preset_def_diag(
        &mut self,
        params: &[(String, Option<Expression>)],
        body: &PresetBody,
        loc: &SourceLocation,
        env: &Environment,
    ) {
        let mut p_env = env.child_scope_with_capacity(params.len() * 2);
        for (p, _) in params {
            p_env.set(p.clone(), RuntimeValue::Bool(true));
            super::param_bounds::clear_diag_scalar_quantity(p, &mut p_env);
        }
        match body {
            PresetBody::Instrument(expr) => {
                if let Some(call) = Self::root_ctor_call_full_in_env(expr, &p_env) {
                    self.validate_ctor_call(
                        &call.callee,
                        call.args,
                        call.named_args,
                        call.loc,
                        loc,
                        &p_env,
                    );
                }
                self.validate_preset_instrument_methods(expr, loc, &p_env);
                self.validate_chain_calls_in_expr(expr, &p_env);
            }
            PresetBody::Fragment(steps) => {
                for step in steps {
                    self.validate_known_chain_method(&step.method, loc, &p_env);
                    self.validate_chain_method_named_args(
                        &step.method,
                        &step.args,
                        Some(&step.named_args),
                        loc,
                        &p_env,
                    );
                    for a in &step.args {
                        self.validate_chain_calls_in_expr(a, &p_env);
                    }
                }
            }
        }
        for (p, def_opt) in params {
            let Some(def_expr) = def_opt else {
                continue;
            };
            let mut sinks = Vec::new();
            match body {
                PresetBody::Instrument(expr) => {
                    Self::collect_formal_sinks_in_expr(
                        expr,
                        p,
                        &p_env,
                        env,
                        MAX_PRESET_SINK_DEPTH,
                        &mut sinks,
                    );
                }
                PresetBody::Fragment(steps) => {
                    Self::collect_formal_sinks_in_fragment_steps(
                        steps,
                        p,
                        env,
                        MAX_PRESET_SINK_DEPTH,
                        &mut sinks,
                    );
                }
            }
            for (sink_callee, sink_canon, sink_param) in sinks {
                self.validate_single_named_tag_or_symbolic_arg_in_env(
                    &sink_callee,
                    &sink_canon,
                    &sink_param,
                    def_expr,
                    None,
                    Some(env),
                );
                self.validate_single_param_unit_and_range_in_env(
                    &sink_callee,
                    &sink_canon,
                    &sink_param,
                    def_expr,
                    env,
                );
            }
        }
    }

    fn validate_preset_instrument_methods(
        &mut self,
        expr: &Expression,
        fallback_loc: &SourceLocation,
        env: &Environment,
    ) {
        if Self::is_module_qualified_call(expr, env) {
            return;
        }
        if let Expression::MethodCall {
            object,
            method,
            loc,
            ..
        } = expr
        {
            self.validate_preset_instrument_methods(object, fallback_loc, env);
            let use_loc = if loc.line > 0 { loc } else { fallback_loc };
            self.validate_known_chain_method(method, use_loc, env);
        }
    }

    pub(super) fn validate_voice_symbolic_tag(
        &mut self,
        p_low: &str,
        tag: &str,
        t_low: &str,
        tloc: &SourceLocation,
    ) {
        if p_low == "voice" && !super::param_bounds::VALID_VOICE_PRESETS.contains(&t_low) {
            self.emit_strict_diag(
                format!("Unknown Voice preset '#{tag}'."),
                tloc.line,
                tloc.column,
                SEVERITY_ERROR,
                Some("#nova".to_string()),
                None,
            );
        } else if matches!(p_low, "model" | "fallback")
            && !matches!(
                t_low,
                "formant"
                    | "klatt"
                    | "flm"
                    | "flm_rvq"
                    | "rvq"
                    | "edge0"
                    | "edge0_8b"
                    | "flm_audio"
                    | "pocket_tts"
                    | "tts"
                    | "neural"
                    | "neural_tts"
                    | "gemini_tts"
                    | "ferrislm"
                    | "ferris_lm"
            )
        {
            self.emit_strict_diag(
                format!(
                    "Unknown Voice model '#{tag}'; expected #formant, #flm, #pocket_tts, #flm_rvq, or #edge0."
                ),
                tloc.line,
                tloc.column,
                SEVERITY_ERROR,
                Some("#formant".to_string()),
                None,
            );
        } else if p_low == "vowel" && !super::tag_and_lock_validation::VALID_VOWELS.contains(&t_low)
        {
            self.emit_strict_diag(
                format!("Unknown Voice vowel '#{tag}'; expected #a, #e, #i, #o, or #u."),
                tloc.line,
                tloc.column,
                SEVERITY_ERROR,
                Some("#a".to_string()),
                None,
            );
        } else if matches!(p_low, "slice" | "slices") {
            let valid_slice_tag = !t_low.is_empty()
                && !t_low.chars().all(|c| c.is_ascii_digit())
                && matches!(
                    t_low,
                    "even"
                        | "syllable"
                        | "syllables"
                        | "auto"
                        | "line"
                        | "lines"
                        | "bar"
                        | "bars"
                        | "verse"
                        | "phrase"
                        | "legato"
                        | "off"
                        | "none"
                );
            if !valid_slice_tag {
                self.emit_strict_diag(
                    format!(
                        "Unknown Voice slice mode '#{tag}'; expected #syllable, #even, #auto, #line, #bar, #phrase, #legato, or #off."
                    ),
                    tloc.line,
                    tloc.column,
                    SEVERITY_ERROR,
                    Some("#syllable".to_string()),
                    None,
                );
            }
        }
    }

    fn validate_sweep_endpoint_tags(&mut self, dotted: &str, expr: &Expression, env: &Environment) {
        if let Expression::Sweep { from, to, .. } = expr {
            self.validate_sweep_endpoint_tags(dotted, from, env);
            self.validate_sweep_endpoint_tags(dotted, to, env);
        } else if Self::member_access_dotted_path(expr).as_deref() != Some(dotted) {
            self.validate_member_assignment_tag_value(dotted, expr, env);
            self.validate_member_assignment_unit_and_range(dotted, expr, env);
        }
    }

    pub(super) fn validate_sweep_stmt_diag(&mut self, expr: &Expression, env: &Environment) {
        let mut cur = expr;
        while let Expression::Sweep { from, .. } = cur {
            cur = from.as_ref();
        }
        if let Some(dotted) = Self::member_access_dotted_path(cur) {
            if let Some(prefix) = dotted.strip_suffix(".voicing") {
                let root = prefix.split('.').next().unwrap_or(prefix);
                if !self.is_known_track_or_binding(root, env) {
                    let loc = cur.location();
                    self.emit_strict_diag(
                        format!("Unknown track '{root}' in parameter ramp '{dotted}'."),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                }
                return;
            }
            self.validate_param_target_path(&dotted, cur.location(), env, "parameter ramp");
            self.validate_sweep_endpoint_tags(&dotted, expr, env);
        }
    }

    pub(super) fn validate_method_sweep_ramp_diag(
        &mut self,
        inner_obj: &Expression,
        inner_method: &str,
        inner_args: &[Expression],
        loc: &SourceLocation,
        env: &Environment,
    ) {
        if !inner_args
            .iter()
            .any(|a| matches!(a, Expression::Sweep { .. }))
        {
            return;
        }
        let m_low = inner_method.to_ascii_lowercase();
        if matches!(
            m_low.as_str(),
            "play"
                | "vel"
                | "velocity"
                | "swell"
                | "crescendo"
                | "decrescendo"
                | "fade_vel"
                | "voicing"
        ) {
            return;
        }
        if let Some(prefix) = Self::member_access_dotted_path(inner_obj) {
            if matches!(m_low.as_str(), "pan" | "tune") {
                let target_line = loc.line.max(1);
                let target_col = loc.column.max(1);
                let removed_prefix = format!("RemovedSpelling: '.{inner_method}()'");
                self.diagnostics.retain(|d| {
                    !(d.line == target_line
                        && d.column == target_col
                        && d.code == Some(crate::types::DiagnosticCode::RemovedSpelling)
                        && d.message.starts_with(&removed_prefix))
                });
            }
            let dotted = format!("{prefix}.{inner_method}");
            self.validate_param_target_path(&dotted, loc, env, "parameter ramp");
            for arg in inner_args {
                if matches!(arg, Expression::Sweep { .. }) {
                    self.validate_sweep_endpoint_tags(&dotted, arg, env);
                }
            }
        }
    }
}
