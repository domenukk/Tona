//! Strict single-dialect diagnostics (`SPEC.md` §1, §8.2, §20, Appendix B).

mod clip_and_track_diag;
mod coded_diag;
mod drum_bounds;
mod out_of_range;
mod param_bounds;
mod pattern_transform_args;
mod preset_and_refs;
mod preset_param_sinks;
mod removed_spellings;
mod shader_fn_scope;
mod tag_and_lock_helpers;
mod tag_and_lock_validation;
mod timeline_and_unused;
mod unused_modulators;

use hashbrown::{HashMap, HashSet};

pub use self::preset_param_sinks::{
    resolve_fx_preset_formal_name, resolve_synth_preset_formal_name,
};
use super::{
    Diagnostic, Environment, Evaluator, Expression, RuntimeValue, SEVERITY_ERROR, SourceLocation,
    Statement,
};

type SynthDefParts<'a> = (&'a [(String, Option<Expression>)], &'a [Statement]);

struct DeclarationDiagRef<'a> {
    kind: &'a str,
    name: &'a str,
    module_type: Option<&'a str>,
    init: Option<&'a Expression>,
    config: Option<&'a HashMap<String, Expression>>,
    loc: &'a SourceLocation,
}

impl Evaluator {
    pub(crate) fn emit_strict_diag(
        &mut self,
        msg: String,
        line: usize,
        col: usize,
        sev: &'static str,
        sug: Option<String>,
        help: Option<String>,
    ) {
        let mut diag = Diagnostic::new(
            msg,
            if line > 0 { line } else { 1 },
            if col > 0 { col } else { 1 },
            sev,
        );
        if let Some(ref h) = help {
            diag.help = Some(h.clone().into());
        } else if let Some(ref s) = sug {
            diag.help = Some(format!("did you mean '{s}'?").into());
        }
        if let Some(ref s) = sug {
            diag.suggestion = Some(s.clone().into());
        }
        self.diagnostics.push(diag);
    }

    pub(crate) fn emit_removed_spelling_diag(
        &mut self,
        msg: String,
        line: usize,
        col: usize,
        sug: String,
        help: String,
    ) {
        let mut diag = Diagnostic::new(
            msg,
            if line > 0 { line } else { 1 },
            if col > 0 { col } else { 1 },
            SEVERITY_ERROR,
        )
        .with_code(crate::types::DiagnosticCode::RemovedSpelling);
        diag.suggestion = Some(sug.into());
        diag.help = Some(help.into());
        self.diagnostics.push(diag);
    }

    #[must_use]
    pub(crate) fn removed_param_replacement(param: &str) -> Option<&'static str> {
        let p_low = param.trim().to_ascii_lowercase();
        crate::evaluator::constants::REMOVED_PARAM_SPELLINGS
            .iter()
            .find(|&&(r, _)| r == p_low)
            .map(|&(_, canon)| canon)
    }

    #[must_use]
    pub(crate) fn removed_dotted_or_leaf_param_replacement(param: &str) -> Option<String> {
        let trimmed = param.trim();
        let (prefix_opt, leaf) = trimmed
            .rsplit_once('.')
            .map_or((None, trimmed), |(p, s)| (Some(p), s));
        let rep = Self::removed_param_replacement(leaf)?;
        Some(match prefix_opt {
            Some(prefix)
                if crate::audio_engine_bridge::drum_params::is_known_drum_voice(prefix)
                    && crate::audio_engine_bridge::drum_params::is_valid_drum_subpad_param(rep) =>
            {
                format!("{prefix}.{rep}")
            }
            _ => rep.to_string(),
        })
    }

    #[must_use]
    pub(crate) fn resolve_synth_def_with_env<'a>(
        mod_type: &str,
        env: &'a Environment,
    ) -> Option<(SynthDefParts<'a>, Option<&'a Environment>)> {
        if let Some(RuntimeValue::SynthDefinition {
            params,
            body,
            lexical_env,
            ..
        }) = env.get(mod_type)
        {
            return Some(((params.as_slice(), body.as_slice()), lexical_env.as_deref()));
        }
        if let Some(RuntimeValue::SynthDefinition {
            params,
            body,
            lexical_env,
            ..
        }) = env.peek_case_insensitive(mod_type)
        {
            return Some(((params.as_slice(), body.as_slice()), lexical_env.as_deref()));
        }
        if let Some((m, rest)) = mod_type.split_once('.')
            && let Some(RuntimeValue::Module(m_env)) = env.get(m)
        {
            return Self::resolve_synth_def_with_env(rest, m_env)
                .map(|(parts, le)| (parts, le.or_else(|| Some(m_env.as_ref()))));
        }
        None
    }

    #[must_use]
    pub(crate) fn resolve_synth_def_in_env<'a>(
        mod_type: &str,
        env: &'a Environment,
    ) -> Option<SynthDefParts<'a>> {
        Self::resolve_synth_def_with_env(mod_type, env).map(|(parts, _)| parts)
    }

    #[must_use]
    pub(crate) fn resolve_canonical_module_in_env(callee: &str, env: &Environment) -> String {
        const MAX_SYNTH_DEF_DEPTH: usize = 8;
        let mut current: alloc::borrow::Cow<'_, str> = alloc::borrow::Cow::Borrowed(callee);
        let mut cur_env = env;
        for depth in 0..MAX_SYNTH_DEF_DEPTH {
            let resolved = if depth == 0 {
                Self::resolve_synth_def_with_env(&current, cur_env)
            } else {
                Self::resolve_synth_def_with_env(&current, cur_env)
                    .or_else(|| Self::resolve_synth_def_in_modules_with_env(&current, env))
            };
            let Some(((_, body), def_lex_env)) = resolved else {
                break;
            };
            if let Some(le) = def_lex_env {
                cur_env = le;
            }
            let mut next_callee = None;
            for s in body {
                if let Statement::ExpressionStatement { expression, .. }
                | Statement::Declaration {
                    init: Some(expression),
                    ..
                } = s
                    && let Some((inner, _, _)) = Self::root_ctor_call_in_env(expression, cur_env)
                    && !inner.eq_ignore_ascii_case(&current)
                {
                    next_callee = Some(inner);
                    break;
                }
            }
            let Some(inner) = next_callee else {
                break;
            };
            current = inner;
        }
        crate::audio_engine_bridge::resolve_canonical_module(&current)
    }

    #[must_use]
    pub(crate) fn is_valid_param(mod_type: &str, param: &str) -> bool {
        if Self::removed_dotted_or_leaf_param_replacement(param).is_some() {
            return false;
        }
        if mod_type.is_empty() {
            return crate::audio_engine_bridge::is_valid_module_parameter(param);
        }
        let m_low = mod_type.to_ascii_lowercase();
        if m_low == "masterbus" || m_low == "master" || m_low == "out" {
            return crate::audio_engine_bridge::is_valid_param_for_canonical_module(
                "MasterBus",
                param,
            );
        }
        crate::audio_engine_bridge::is_valid_param_for_canonical_module(mod_type, param)
    }

    #[must_use]
    pub(crate) fn is_valid_param_in_env(mod_type: &str, param: &str, env: &Environment) -> bool {
        Self::is_valid_param_in_env_depth(mod_type, param, env, false)
    }

    #[must_use]
    pub(crate) fn resolve_dotted_module_member<'a>(
        name: &str,
        env: &'a Environment,
    ) -> Option<&'a RuntimeValue> {
        let (first, rest) = name.split_once('.')?;
        let RuntimeValue::Module(m_env) = env.get(first)? else {
            return None;
        };
        if rest.contains('.') {
            return Self::resolve_dotted_module_member(rest, m_env);
        }
        m_env.get(rest).or_else(|| {
            m_env
                .values()
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(rest))
                .map(|(_, v)| v)
        })
    }

    #[must_use]
    pub(crate) fn is_known_ctor(name: &str, env: &Environment) -> bool {
        let lower = name.to_ascii_lowercase();
        crate::audio_engine_bridge::is_known_audio_module(name)
            || Self::resolve_synth_def_in_env(name, env).is_some()
            || Self::is_env_callable_ctor(name, &lower, env)
            || matches!(
                lower.as_str(),
                "loop"
                    | "every"
                    | "section"
                    | "sec"
                    | "sect"
                    | "at"
                    | "last"
                    | "pickup"
                    | "roll"
                    | "assert"
                    | "assert_eq"
                    | "assert_ne"
                    | "assert_audio"
                    | "print"
                    | "chord"
                    | "scale"
                    | "bpm"
                    | "root"
                    | "meter"
                    | "swing"
                    | "groove"
                    | "kit"
                    | "load_kit"
                    | "fast"
                    | "slow"
                    | "speed"
                    | "maybe"
                    | "random"
                    | "rand"
                    | "choose"
                    | "pick"
                    | "song"
                    | "live"
                    | "arrangement"
                    | "perform"
                    | "test"
                    | "drums"
                    | "drumkit"
                    | "macro"
                    | "preset"
                    | "progression"
                    | "adsr"
                    | "euclid"
                    | "stack"
                    | "resample"
                    | "async_resample"
                    | "jump"
                    | "seek"
                    | "transition"
                    | "trans"
                    | "automate"
                    | "ramp"
                    | "sweep"
                    | "plugin"
                    | "external_plugin"
                    | "externalplugin"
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
                    | "tine_piano"
                    | "tinepiano"
                    | "random_notes"
                    | "rand_notes"
                    | "random_rhythm"
                    | "rand_rhythm"
                    | "random_chord"
                    | "rand_chord"
                    | "drunk"
                    | "drunk_walk"
                    | "tempo_ramp"
                    | "bpm_ramp"
                    | "prob"
                    | "chance"
                    | "chance_block"
                    | "scramble"
                    | "shuffle"
                    | "half_time"
                    | "double_time"
                    | "every_n"
                    | "every_nth"
                    | "multisample"
                    | "soundfont"
                    | "sfz"
                    | "rompler"
                    | "voice"
                    | "tts"
                    | "ferris_voice"
                    | "vocal"
            )
            || name.split_once('.').is_some_and(|(m, f)| {
                env.get(m).is_some_and(|v| match v {
                    RuntimeValue::Module(e) => e.get(f).is_some(),
                    _ => false,
                })
            })
    }

    fn try_validate_filter_topology_kwarg(
        &mut self,
        callee: &str,
        canonical: &str,
        pn: &str,
        pe: &Expression,
    ) -> bool {
        if !matches!(
            pn.to_ascii_lowercase().as_str(),
            "type" | "filter_type" | "mode"
        ) {
            return false;
        }
        let raw_tag = match pe {
            Expression::SymbolTag { tag, .. } => Some(tag.as_str()),
            Expression::StringLiteral { value, .. } => Some(value.as_str()),
            _ => None,
        };
        if let Some(tag) = raw_tag
            && crate::audio_engine_bridge::instrument_params::resolve_filter_topology_for_module(
                canonical, tag,
            )
            .is_none()
        {
            let pl = pe.location();
            let clean = tag.trim().trim_start_matches(['#', ':']);
            let clean_low = clean.to_ascii_lowercase();
            if self.check_removed_brand_tag(&clean_low, pl) {
                return true;
            }
            self.emit_strict_diag(
                format!(
                    "Unknown filter type '#{clean}' on '{callee}'; expected one of #svf, #ladder, #ladder12, #ladder18, #ladder24, #diode, #sallen_key, #sallen_key_hp, #morph."
                ),
                pl.line,
                pl.column,
                SEVERITY_ERROR,
                Some("#ladder".to_string()),
                Some(
                    "expected one of #svf, #ladder, #ladder12, #ladder18, #ladder24, #diode, #sallen_key, #sallen_key_hp, #morph"
                        .to_string(),
                ),
            );
            return true;
        }
        false
    }

    pub(crate) fn validate_module_named_args(
        &mut self,
        callee: &str,
        n_args: &HashMap<String, Expression>,
        env: &Environment,
    ) {
        let canonical = Self::resolve_canonical_module_in_env(callee, env);
        let synth_formal_params = Self::resolve_synth_def_in_env(callee, env).map(|(p, _)| p);
        let is_synth_def_call = synth_formal_params.is_some();
        let is_filter_mod =
            crate::audio_engine_bridge::instrument_params::is_filter_topology_module(&canonical);
        for (pn, pe) in n_args {
            let pl = pe.location();
            if let Some(replacement) = Self::removed_dotted_or_leaf_param_replacement(pn) {
                self.emit_removed_spelling_diag(
                    format!(
                        "RemovedSpelling: parameter '{pn}' is removed per SPEC.md Appendix B; use '{replacement}' instead."
                    ),
                    pl.line,
                    pl.column,
                    replacement.clone(),
                    format!("use '{replacement}'"),
                );
                continue;
            }
            if is_filter_mod && self.try_validate_filter_topology_kwarg(callee, &canonical, pn, pe)
            {
                continue;
            }
            if is_synth_def_call
                && self.try_validate_preset_stage_override(callee, &canonical, pn, pe, env)
            {
                continue;
            }
            let resolved_formal =
                synth_formal_params.and_then(|params| resolve_synth_preset_formal_name(params, pn));
            let is_formal_param = resolved_formal.is_some();
            if !is_formal_param
                && is_synth_def_call
                && self
                    .try_validate_preset_downstream_bare_override(callee, &canonical, pn, pe, env)
            {
                continue;
            }
            if is_formal_param || Self::is_valid_param_in_env(callee, pn, env) {
                if let Some(formal_name) = resolved_formal {
                    self.validate_preset_formal_arg(callee, formal_name, pe, env);
                } else {
                    let has_var_choose = matches!(
                        pe,
                        Expression::Choose { choices, .. }
                            if choices.iter().any(|c| matches!(c, Expression::Identifier { .. }))
                    );
                    if is_synth_def_call || has_var_choose {
                        self.validate_single_named_tag_or_symbolic_arg_in_env(
                            callee,
                            &canonical,
                            pn,
                            pe,
                            Some(n_args),
                            Some(env),
                        );
                    }
                    let leaf_pn = if canonical == crate::types::constants::MODULE_DRUM_MACHINE {
                        pn.split_once('.').map_or(pn.as_str(), |(_, sub)| sub)
                    } else {
                        pn.as_str()
                    };
                    let eff_canon = if matches!(
                        canonical.as_str(),
                        crate::types::constants::MODULE_LOW_PASS
                            | crate::types::constants::MODULE_HIGH_PASS
                    ) && matches!(
                        leaf_pn.trim().to_ascii_lowercase().as_str(),
                        "drv" | "drive"
                    ) {
                        crate::types::constants::MODULE_LADDER_FILTER
                    } else {
                        canonical.as_str()
                    };
                    self.validate_single_param_unit_and_range_in_env(
                        callee, eff_canon, leaf_pn, pe, env,
                    );
                }
            } else {
                let sug_target = if is_synth_def_call {
                    canonical.as_str()
                } else {
                    callee
                };
                let sug = Self::find_closest_param_suggestion(sug_target, pn);
                self.emit_strict_diag(
                    format!(
                        "Unrecognized parameter '{pn}' for module '{callee}'; did you mean '{sug}'?"
                    ),
                    pl.line,
                    pl.column,
                    SEVERITY_ERROR,
                    Some(sug),
                    None,
                );
            }
        }
    }

    pub(crate) fn validate_chain_calls_in_expr(&mut self, expr: &Expression, env: &Environment) {
        if Self::is_module_qualified_call(expr, env) {
            return;
        }
        if let Expression::MethodCall {
            object,
            method,
            args,
            named_args,
            loc,
        } = expr
        {
            self.validate_chain_calls_in_expr(object, env);
            if method == crate::parser::CALL_INVOKE_METHOD
                || method == crate::parser::ARRAY_INDEX_METHOD
            {
                self.validate_callable_invoke_chain_args(args, named_args.as_ref(), env);
                return;
            }
            let has_sweep_arg = args.iter().any(|a| matches!(a, Expression::Sweep { .. }));
            if Self::root_ctor_call_in_env(expr, env).is_some()
                || (!has_sweep_arg && Self::is_rooted_at_fn_param(object, env))
            {
                self.validate_known_chain_method(method, loc, env);
            }
            if method.eq_ignore_ascii_case("duck") {
                self.validate_duck_method_args(args, env);
            }
            if !crate::evaluator::methods::sequencing::chord_performance::is_chord_comp_method_call(
                method,
                args,
                named_args.as_ref(),
            ) {
                self.validate_chain_method_named_args(method, args, named_args.as_ref(), loc, env);
            }
        }
    }

    pub(crate) fn validate_ctor_call(
        &mut self,
        callee: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        cloc: &SourceLocation,
        fallback_loc: &SourceLocation,
        env: &Environment,
    ) {
        let is_removed_ctor = self.check_removed_ctor_name(callee, cloc, fallback_loc);
        if !Self::is_known_ctor(callee, env) && !is_removed_ctor {
            self.emit_unknown_or_noncallable_ctor_diag(callee, cloc, fallback_loc, env);
            return;
        }
        let is_env_bound_track = callee
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase())
            && matches!(env.get(callee), Some(RuntimeValue::NodeRef(_)));
        if !is_env_bound_track
            && !self.validate_synth_def_call_signature(
                &preset_param_sinks::CtorCallDiag {
                    callee: alloc::borrow::Cow::Borrowed(callee),
                    args,
                    named_args,
                    loc: cloc,
                },
                env,
            )
        {
            self.validate_ctor_positional_args(callee, args, env);
        }
        if let Some(n_args) = named_args {
            let c_low = callee.to_ascii_lowercase();
            let is_builtin_voice_or_sampler =
                matches!(c_low.as_str(), "voice" | "audio" | "sample" | "looper");
            let is_module_or_synth = !is_env_bound_track
                && (is_builtin_voice_or_sampler
                    || crate::audio_engine_bridge::is_known_audio_module(callee)
                    || Self::resolve_synth_def_in_env(callee, env).is_some());
            if is_module_or_synth {
                self.validate_module_named_args(callee, n_args, env);
            } else if matches!(env.get(callee), Some(RuntimeValue::NodeRef(_))) {
                if let Some(Expression::StringLiteral { value, .. }) = args.first()
                    && crate::evaluator::audio_tracks::is_audio_file_path(value)
                {
                    self.validate_audio_clip_play_kwargs(n_args, env);
                } else {
                    self.validate_track_clone_overrides_diag(callee, n_args, env);
                }
            }
        }
    }

    #[must_use]
    pub(super) fn resolve_node_key<'a>(
        &self,
        root: &'a str,
        env: &'a Environment,
    ) -> alloc::borrow::Cow<'a, str> {
        if let Some(RuntimeValue::NodeRef(node_key)) = env.get(root) {
            if let Some((mod_ns, _)) = node_key.rsplit_once("__") {
                let candidate = alloc::format!("{mod_ns}__{root}");
                if self.nodes.contains_key(&candidate)
                    || self.voice_configs.contains_key(&candidate)
                {
                    return alloc::borrow::Cow::Owned(candidate);
                }
                return alloc::borrow::Cow::Borrowed(node_key.as_str());
            }
            if self.nodes.contains_key(root) || self.voice_configs.contains_key(root) {
                return alloc::borrow::Cow::Borrowed(root);
            }
            return alloc::borrow::Cow::Borrowed(node_key.as_str());
        }
        alloc::borrow::Cow::Borrowed(root)
    }

    #[must_use]
    fn build_module_body_diag_env(
        body: &[Statement],
        outer_env: &Environment,
        mod_env: &Environment,
    ) -> Environment {
        let mut merged = outer_env.clone();
        for (k, v) in mod_env.values() {
            merged.set(k.clone(), v.clone());
        }
        Self::build_diag_env_with_active_kits(body, &merged)
    }

    pub(crate) fn validate_statement_diagnostics(
        &mut self,
        stmt: &Statement,
        env: &Environment,
        sections: &HashSet<String>,
        in_section: bool,
    ) {
        let stmt_cow =
            crate::parser::scoped_kits::maybe_rewrite_stmt(stmt, env.scoped_kits(), None);
        let stmt = stmt_cow.as_ref();
        if let Statement::ModuleDef { name, body, .. } = stmt
            && let Some(RuntimeValue::Module(mod_env)) = env.get(name)
        {
            let mod_diag_env = Self::build_module_body_diag_env(body, env, mod_env);
            for s in body {
                self.validate_statement_diagnostics(s, &mod_diag_env, sections, true);
            }
            return;
        }
        self.check_removed_in_stmt(stmt, env, false, in_section);
        self.validate_statement_diagnostics_body(stmt, env, sections, in_section);
    }

    pub(super) fn validate_statement_diagnostics_body(
        &mut self,
        stmt: &Statement,
        env: &Environment,
        sections: &HashSet<String>,
        in_section: bool,
    ) {
        match stmt {
            Statement::GlobalSetting {
                setting,
                value,
                loc,
            } => {
                self.validate_global_setting_diag(setting, value, loc, env);
            }
            Statement::Declaration {
                kind,
                name,
                module_type,
                init,
                config,
                loc,
            } => {
                self.validate_declaration_diag(
                    DeclarationDiagRef {
                        kind,
                        name,
                        module_type: module_type.as_deref(),
                        init: init.as_ref(),
                        config: config.as_ref(),
                        loc,
                    },
                    env,
                );
            }
            Statement::Assignment {
                target: Expression::Identifier { name: lhs_name, .. },
                value,
                loc,
            } => {
                if let Some(call) = Self::root_ctor_call_full_in_env(value, env) {
                    self.validate_bus_self_membership(
                        lhs_name.as_str(),
                        &call.callee,
                        call.args,
                        loc,
                    );
                    self.validate_ctor_call(
                        &call.callee,
                        call.args,
                        call.named_args,
                        call.loc,
                        loc,
                        env,
                    );
                }
                self.validate_chain_calls_in_expr(value, env);
            }
            Statement::Assignment {
                target: target @ Expression::MemberAccess { property, .. },
                value,
                ..
            } => {
                if !matches!(property.as_str(), "text" | "lyrics" | "say")
                    && let Some(dotted) = Self::member_access_dotted_path(target)
                {
                    if in_section {
                        self.validate_param_target_path(
                            &dotted,
                            target.location(),
                            env,
                            "parameter assignment",
                        );
                        self.validate_section_member_assignment_value(&dotted, value, env);
                    } else {
                        self.validate_member_assignment_tag_value(&dotted, value, env);
                    }
                }
                self.validate_chain_calls_in_expr(value, env);
            }
            Statement::PipeStatement {
                source,
                operator,
                destination,
                chain,
                ..
            } => {
                self.validate_pipe_statement_diag(source, operator, destination, chain, env);
            }
            Statement::PresetDef {
                params, body, loc, ..
            } => {
                self.validate_preset_def_diag(params, body, loc, env);
            }
            Statement::ExpressionStatement { expression, loc } => {
                self.validate_expr_stmt_diag(expression, loc, env, sections, in_section);
            }
            Statement::ModuleDef { name, body, .. } => {
                if let Some(RuntimeValue::Module(mod_env)) = env.get(name) {
                    let mod_diag_env = Self::build_module_body_diag_env(body, env, mod_env);
                    for s in body {
                        self.validate_statement_diagnostics_body(s, &mod_diag_env, sections, true);
                    }
                } else {
                    for s in body {
                        self.validate_statement_diagnostics_body(s, env, sections, true);
                    }
                }
            }
            Statement::LoopStatement { body, .. } | Statement::TestBlock { body, .. } => {
                for s in body {
                    self.validate_statement_diagnostics_body(s, env, sections, true);
                }
            }
            Statement::FunctionDef {
                name, params, body, ..
            } => {
                if Self::is_shader_function_def(name.as_str(), params, body, env) {
                    let mut fn_env = env.child_scope_with_capacity(params.len() * 2);
                    for p in params {
                        fn_env.set(p.clone(), RuntimeValue::Bool(true));
                        param_bounds::clear_diag_scalar_quantity(p, &mut fn_env);
                    }
                    for s in body {
                        self.validate_fn_body_statement_diag(s, &fn_env);
                    }
                } else {
                    let mut fn_scope_env = env.child_scope_with_capacity(2);
                    fn_scope_env.set("__in_user_fn_body__".to_string(), RuntimeValue::Bool(true));
                    self.validate_non_shader_fn_body(params, body, &fn_scope_env, sections);
                }
            }
            Statement::SynthDef { params, body, .. } => {
                let mut sd_env = env.child_scope_with_capacity(params.len() * 2);
                for (p, _) in params {
                    sd_env.set(p.clone(), RuntimeValue::Bool(true));
                    param_bounds::clear_diag_scalar_quantity(p, &mut sd_env);
                }
                for s in body {
                    self.validate_statement_diagnostics_body(s, &sd_env, sections, true);
                }
            }
            Statement::MacroDef(macro_def) => {
                self.validate_macro_def_diag(macro_def, env);
            }
            Statement::Mix(mix_block) => {
                self.validate_mix_block_diag(mix_block);
            }
            Statement::Return {
                value: Some(expr), ..
            } => {
                self.validate_chain_calls_in_expr(expr, env);
            }
            _ => {}
        }
    }

    fn validate_declaration_diag(&mut self, decl: DeclarationDiagRef<'_>, env: &Environment) {
        let DeclarationDiagRef {
            kind,
            name,
            module_type,
            init,
            config,
            loc,
        } = decl;
        let raw_kind = kind.strip_prefix("allow_unused:").unwrap_or(kind);
        if let Some(block_kw) = raw_kind.strip_prefix("drums_block:") {
            self.emit_removed_spelling_diag(
                format!(
                    "RemovedSpelling: '{block_kw} {{ }}' block is removed per SPEC.md Appendix B; use 'kit: #punchy_dance' or '{name} = Drum(#{name})' instead."
                ),
                loc.line,
                loc.column,
                format!("{name} = Drum(#{name})"),
                "use 'kit: #x' or 'name = Drum(#voice)'".to_string(),
            );
            return;
        }
        let is_fn_local_let = raw_kind == "let" && env.get("__in_user_fn_body__").is_some();
        if raw_kind != "kit_voice"
            && !is_fn_local_let
            && matches!(
                raw_kind,
                "let"
                    | "const"
                    | "synth"
                    | "syn"
                    | "inst"
                    | "instrument"
                    | "fx"
                    | "eff"
                    | "effect"
                    | "filt"
                    | "filter"
                    | "smp"
                    | "sample"
                    | "plugin"
                    | "mod"
                    | "seq"
                    | "drum"
                    | "drums"
                    | "drumkit"
            )
        {
            self.emit_removed_spelling_diag(
                format!(
                    "RemovedSpelling: '{raw_kind}' declaration prefix is removed per SPEC.md §8 & Appendix B; use '{name} = ...' instead."
                ),
                loc.line,
                loc.column,
                format!("{name} ="),
                format!("use '{name} = ...' without '{raw_kind}'"),
            );
        }
        if let Some(m) = module_type {
            let is_removed = raw_kind != "kit_voice" && self.check_removed_ctor_name(m, loc, loc);
            if !Self::is_known_ctor(m, env) && !is_removed {
                let sug = crate::audio_engine_bridge::closest_module_name(m);
                self.emit_strict_diag(
                    crate::audio_engine_bridge::unknown_module_message(m, sug.as_deref()),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    sug,
                    None,
                );
            }
        }
        if raw_kind != "kit_voice"
            && let Some(init_expr) = init
        {
            if let Expression::Identifier {
                name: src_ident,
                loc: iloc,
            } = init_expr
                && let Some(msg) = Self::missing_kit_voice_diag_message(src_ident.as_str(), env)
            {
                self.emit_strict_diag(msg, iloc.line, iloc.column, SEVERITY_ERROR, None, None);
            }
            if let Some(call) = Self::root_ctor_call_full_in_env(init_expr, env) {
                self.validate_bus_self_membership(name, &call.callee, call.args, loc);
                self.validate_ctor_call(
                    &call.callee,
                    call.args,
                    call.named_args,
                    call.loc,
                    loc,
                    env,
                );
            }
            self.validate_chain_calls_in_expr(init_expr, env);
        }
        if let Some(cfg) = config {
            let inferred_callee = init.and_then(|e| Self::root_ctor_call_in_env(e, env));
            let t_mod = module_type
                .or_else(|| inferred_callee.as_ref().map(|(c, _, _)| c.as_ref()))
                .unwrap_or(name);
            if t_mod.chars().next().is_some_and(|c| c.is_ascii_lowercase())
                && matches!(env.get(t_mod), Some(RuntimeValue::NodeRef(_)))
            {
                self.validate_track_clone_overrides_diag(t_mod, cfg, env);
            } else {
                if init.is_none() {
                    let _checked = self.validate_synth_def_call_signature(
                        &preset_param_sinks::CtorCallDiag {
                            callee: alloc::borrow::Cow::Borrowed(t_mod),
                            args: &[],
                            named_args: Some(cfg),
                            loc,
                        },
                        env,
                    );
                }
                self.validate_module_named_args(t_mod, cfg, env);
                if Self::resolve_synth_def_in_env(t_mod, env).is_none() {
                    let canonical = Self::resolve_canonical_module_in_env(t_mod, env);
                    for (pn, pe) in cfg {
                        self.validate_single_named_tag_arg(t_mod, &canonical, pn, pe);
                    }
                }
            }
        }
    }

    #[must_use]
    pub(crate) fn is_known_track_or_binding(&self, name: &str, env: &Environment) -> bool {
        if Self::missing_kit_voice_diag_message(name, env).is_some() {
            return false;
        }
        name.eq_ignore_ascii_case("harmony")
            || name.eq_ignore_ascii_case("master")
            || name.eq_ignore_ascii_case("out")
            || matches!(name, "space" | "echo" | "dist")
            || self.voice_configs.contains_key(name)
            || env.get(name).is_some_and(|v| match v {
                RuntimeValue::SynthDefinition { .. } => false,
                RuntimeValue::NodeRef(id) => self.nodes.contains_key(id.as_str()),
                _ => true,
            })
    }

    fn root_receiver_ident(expr: &Expression) -> Option<(&str, &SourceLocation)> {
        let mut cur = expr;
        loop {
            match cur {
                Expression::Identifier { name, loc } => return Some((name.as_str(), loc)),
                Expression::MemberAccess { object, .. } => cur = object.as_ref(),
                _ => return None,
            }
        }
    }

    fn validate_fn_body_statement_diag(&mut self, stmt: &Statement, env: &Environment) {
        match stmt {
            Statement::Declaration {
                init: Some(e), loc, ..
            }
            | Statement::ExpressionStatement { expression: e, loc }
            | Statement::Return {
                value: Some(e),
                loc,
            }
            | Statement::Assignment { value: e, loc, .. } => {
                if let Some(call) = Self::root_ctor_call_full_in_env(e, env)
                    && (crate::audio_engine_bridge::is_known_audio_module(&call.callee)
                        || Self::is_known_ctor(&call.callee, env))
                {
                    self.validate_ctor_call(
                        &call.callee,
                        call.args,
                        call.named_args,
                        call.loc,
                        loc,
                        env,
                    );
                }
                self.validate_chain_calls_in_expr(e, env);
            }
            _ => {}
        }
    }

    fn validate_method_call_stmt_diag(
        &mut self,
        expression: &Expression,
        loc: &SourceLocation,
        env: &Environment,
        sections: &HashSet<String>,
        in_section: bool,
    ) {
        if let Some(call) = Self::root_ctor_call_full_in_env(expression, env) {
            self.validate_ctor_call(&call.callee, call.args, call.named_args, call.loc, loc, env);
            return;
        }
        let Some((inner_obj, inner_method, inner_args)) = Self::innermost_method_call(expression)
        else {
            return;
        };
        for arg in inner_args {
            if let Expression::Block { statements, .. } = arg {
                for s in statements {
                    self.validate_statement_diagnostics(s, env, sections, true);
                }
            }
        }
        let Some((recv_name, recv_loc)) = Self::root_receiver_ident(inner_obj) else {
            return;
        };
        if !in_section
            && inner_method.eq_ignore_ascii_case("play")
            && matches!(
                recv_name,
                "play" | "stop" | "go" | "back" | "record" | "loop"
            )
            && !self.is_known_track_or_binding(recv_name, env)
        {
            self.emit_strict_diag(
                format!(
                    "Live command '{recv_name}' cannot appear in a file (SPEC.md §16.2, §20); use 'song {{ }}' or 'live {{ }}' instead."
                ),
                recv_loc.line,
                recv_loc.column,
                SEVERITY_ERROR,
                Some("song".to_string()),
                None,
            );
            return;
        }
        if inner_method.eq_ignore_ascii_case("play") {
            self.validate_video_scene_content_in_section(recv_name, inner_args, sections);
            if let Some(Expression::StringLiteral {
                value,
                loc: arg_loc,
            }) = inner_args.first()
            {
                self.validate_audio_file_clip_target(recv_name, value, arg_loc, env);
            }
        }
        if !self.is_known_track_or_binding(recv_name, env) {
            let msg = Self::missing_kit_voice_diag_message(recv_name, env).unwrap_or_else(|| {
                format!("Unknown track or identifier '{recv_name}' (SPEC.md §8, §20).")
            });
            self.emit_strict_diag(
                msg,
                recv_loc.line,
                recv_loc.column,
                SEVERITY_ERROR,
                None,
                None,
            );
            return;
        }
        if inner_method == crate::parser::CALL_INVOKE_METHOD
            || inner_method == crate::parser::ARRAY_INDEX_METHOD
        {
            return;
        }
        self.validate_track_step_locks_in_args(recv_name, inner_method, inner_args, env);
        self.validate_method_sweep_ramp_diag(inner_obj, inner_method, inner_args, loc, env);
        self.validate_method_param_step_seq_diag(inner_obj, inner_method, inner_args, loc, env);
    }

    fn validate_expr_stmt_diag(
        &mut self,
        expression: &Expression,
        loc: &SourceLocation,
        env: &Environment,
        sections: &HashSet<String>,
        in_section: bool,
    ) {
        self.validate_chain_calls_in_expr(expression, env);
        if !in_section
            && let Expression::Identifier { name, loc: id_loc } = expression
            && matches!(name.as_str(), "play" | "stop" | "go" | "back" | "record")
            && !self.is_known_track_or_binding(name.as_str(), env)
        {
            self.emit_strict_diag(
                format!(
                    "Live command '{name}' cannot appear in a file (SPEC.md §16.2, §20); use 'song {{ }}' or 'live {{ }}' instead."
                ),
                id_loc.line,
                id_loc.column,
                SEVERITY_ERROR,
                Some("song".to_string()),
                None,
            );
            return;
        }
        if matches!(expression, Expression::MethodCall { .. }) {
            self.validate_method_call_stmt_diag(expression, loc, env, sections, in_section);
            return;
        }
        if matches!(expression, Expression::Sweep { .. }) {
            self.validate_sweep_stmt_diag(expression, env);
            return;
        }
        let Expression::FunctionCall {
            callee,
            args,
            named_args,
            loc: cloc,
        } = expression
        else {
            return;
        };
        for arg in args {
            if let Expression::Block { statements, .. } = arg {
                for s in statements {
                    self.validate_statement_diagnostics(s, env, sections, true);
                }
            }
        }
        let c_low = callee.to_ascii_lowercase();
        if c_low == "arrangement" || c_low == crate::lexer::constants::KW_ARRANGEMENT {
            self.emit_removed_spelling_diag(
                "RemovedSpelling: 'arrangement { }' is removed per SPEC.md Appendix B; use 'song { }' instead.".into(),
                loc.line,
                loc.column,
                "song".into(),
                "use 'song { }'".into(),
            );
        } else if c_low == "perform" || c_low == crate::lexer::constants::KW_PERFORM {
            self.emit_removed_spelling_diag(
                "RemovedSpelling: 'perform { }' is removed per SPEC.md Appendix B; use 'live { }' instead.".into(),
                loc.line,
                loc.column,
                "live".into(),
                "use 'live { }'".into(),
            );
        } else if c_low == "section"
            || crate::lexer::constants::SECTION_KEYWORDS.contains(&callee.as_str())
        {
            self.validate_section_call_diag(callee, args, named_args.as_ref(), loc, sections);
        } else {
            self.validate_video_scene_content_in_section(callee, args, sections);
            if let Some(Expression::StringLiteral {
                value,
                loc: arg_loc,
            }) = args.first()
            {
                self.validate_audio_file_clip_target(callee, value, arg_loc, env);
            }
            self.validate_ctor_call(callee, args, named_args.as_ref(), cloc, loc, env);
        }
    }
}
