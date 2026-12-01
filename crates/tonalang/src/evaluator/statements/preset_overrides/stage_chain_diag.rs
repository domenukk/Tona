//! Preset chain stage discovery (including `FxPreset` fragment expansion), dotted stage
//! override diagnostics, downstream bare override diagnostics, and identifier-mention helpers.

use crate::{
    evaluator::{Environment, Evaluator, Expression, RuntimeValue, String, Vec},
    types::{FxStep, MacroBody, PresetBody, Statement},
};

const MAX_PRESET_STAGE_DEPTH: usize = 8;
const MAX_MODULE_FX_SEARCH_DEPTH: usize = 4;
const MIN_STAGE_INDEX: usize = 1;

impl Evaluator {
    pub(crate) fn try_validate_preset_stage_override(
        &mut self,
        callee: &str,
        canonical: &str,
        pn: &str,
        pe: &Expression,
        env: &Environment,
    ) -> bool {
        let Some((stage_sel, leaf_pn)) = pn.rsplit_once('.') else {
            return false;
        };
        if canonical == crate::types::constants::MODULE_DRUM_MACHINE
            && crate::theory::drum_voice_note(stage_sel).is_some()
        {
            return false;
        }
        let pl = pe.location();
        let mut stages = Vec::new();
        Self::collect_preset_chain_stages_into(
            callee,
            env,
            env,
            MAX_PRESET_STAGE_DEPTH,
            &mut stages,
        );
        let Some((stage_method, stage_canon)) = Self::match_preset_chain_stage(&stages, stage_sel)
        else {
            self.emit_strict_diag(
                alloc::format!(
                    "Unknown device stage '{stage_sel}' on preset '{callee}' in '{pn}'."
                ),
                pl.line,
                pl.column,
                crate::types::constants::SEVERITY_ERROR,
                None,
                None,
            );
            return true;
        };
        if !Self::is_valid_param_in_env(&stage_method, leaf_pn, env)
            && !Self::is_valid_param(&stage_canon, leaf_pn)
        {
            let sug = Self::find_closest_param_suggestion(&stage_canon, leaf_pn);
            self.emit_strict_diag(
                alloc::format!(
                    "Unrecognized parameter '{leaf_pn}' on device '{stage_method}' in preset '{callee}'; did you mean '{sug}'?"
                ),
                pl.line,
                pl.column,
                crate::types::constants::SEVERITY_ERROR,
                Some(sug),
                None,
            );
            return true;
        }
        let eff_canon = if matches!(
            stage_canon.as_str(),
            crate::types::constants::MODULE_LOW_PASS | crate::types::constants::MODULE_HIGH_PASS
        ) && matches!(
            leaf_pn.trim().to_ascii_lowercase().as_str(),
            "drv" | "drive"
        ) {
            crate::types::constants::MODULE_LADDER_FILTER
        } else {
            stage_canon.as_str()
        };
        self.validate_single_named_tag_arg(&stage_method, &stage_canon, leaf_pn, pe);
        self.validate_single_param_unit_and_range_opts_in_env(
            &stage_method,
            eff_canon,
            leaf_pn,
            pe,
            true,
            Some(env),
        );
        true
    }

    pub(crate) fn try_validate_preset_downstream_bare_override(
        &mut self,
        callee: &str,
        canonical: &str,
        pn: &str,
        pe: &Expression,
        env: &Environment,
    ) -> bool {
        if pn.contains('.') {
            return false;
        }
        let mut stages = Vec::new();
        Self::collect_preset_chain_stages_into(
            callee,
            env,
            env,
            MAX_PRESET_STAGE_DEPTH,
            &mut stages,
        );
        if stages.is_empty() {
            return false;
        }
        if matches!(
            pn.trim().to_ascii_lowercase().as_str(),
            "width" | "wid" | "stereo" | "imager"
        ) && let Some((stage_method, _)) = stages.iter().rev().find(|(_, m_canon)| {
            m_canon.eq_ignore_ascii_case(audio_engine::modules::names::MODULE_STEREO_IMAGER)
        }) {
            self.validate_single_clone_stage_arg_diag(stage_method, pn, pe, env);
            return true;
        }
        let reg = crate::audio_engine_bridge::module_registry();
        if matches!(pn.trim().to_ascii_lowercase().as_str(), "drive" | "drv")
            && !reg
                .get_valid_parameters(canonical)
                .iter()
                .any(|p| p == crate::evaluator::constants::PARAM_DRIVE)
            && let Some((stage_method, _)) = stages.iter().rev().find(|(_, m_canon)| {
                reg.get_valid_parameters(m_canon)
                    .iter()
                    .any(|p| p == crate::evaluator::constants::PARAM_DRIVE)
            })
        {
            self.validate_single_clone_stage_arg_diag(stage_method, pn, pe, env);
            return true;
        }
        if Self::map_auto_filter_override_key(pn).is_some()
            || pn.trim().eq_ignore_ascii_case("hpf")
            || Self::is_companion_filter_env_key(pn)
            || Self::is_bare_synth_envelope_key(pn)
            || Self::is_valid_param_in_env(callee, pn, env)
            || Self::is_valid_param(canonical, pn)
        {
            return false;
        }
        let Some((stage_method, _)) = stages.iter().rev().find(|(stage_method, stage_canon)| {
            Self::is_valid_param_in_env(stage_method, pn, env)
                || Self::is_valid_param(stage_canon, pn)
        }) else {
            return false;
        };
        self.validate_single_clone_stage_arg_diag(stage_method, pn, pe, env);
        true
    }

    pub(super) fn collect_preset_chain_stages_into(
        callee: &str,
        cur_env: &Environment,
        root_env: &Environment,
        depth_left: usize,
        out: &mut Vec<(String, String)>,
    ) {
        if depth_left == 0 {
            return;
        }
        let resolved = Self::resolve_synth_def_with_env(callee, cur_env)
            .or_else(|| Self::resolve_synth_def_in_modules_with_env(callee, root_env));
        let Some(((_, body), def_lex_env)) = resolved else {
            return;
        };
        let body_env = def_lex_env.unwrap_or(cur_env);
        for stmt in body {
            if let Statement::ExpressionStatement { expression, .. }
            | Statement::Declaration {
                init: Some(expression),
                ..
            }
            | Statement::Return {
                value: Some(expression),
                ..
            } = stmt
            {
                Self::collect_expr_chain_stages(expression, body_env, root_env, depth_left, out);
            }
        }
    }

    fn collect_expr_chain_stages(
        expr: &Expression,
        cur_env: &Environment,
        root_env: &Environment,
        depth_left: usize,
        out: &mut Vec<(String, String)>,
    ) {
        if depth_left == 0 {
            return;
        }
        match expr {
            Expression::MethodCall { object, method, .. }
                if !Self::is_module_qualified_call(expr, cur_env) =>
            {
                Self::collect_expr_chain_stages(object, cur_env, root_env, depth_left, out);
                Self::collect_single_chain_step_stage(method, cur_env, root_env, depth_left, out);
            }
            _ => {
                if let Some((inner_callee, _, _)) = Self::root_ctor_call_in_env(expr, cur_env) {
                    Self::collect_preset_chain_stages_into(
                        &inner_callee,
                        cur_env,
                        root_env,
                        depth_left - 1,
                        out,
                    );
                }
            }
        }
    }

    fn collect_single_chain_step_stage(
        method: &str,
        cur_env: &Environment,
        root_env: &Environment,
        depth_left: usize,
        out: &mut Vec<(String, String)>,
    ) {
        if depth_left == 0
            || method == "__preset_params__"
            || method == crate::parser::CALL_INVOKE_METHOD
        {
            return;
        }
        if Self::resolve_synth_def_with_env(method, cur_env).is_some()
            || Self::resolve_synth_def_in_modules_with_env(method, root_env).is_some()
        {
            Self::collect_preset_chain_stages_into(method, cur_env, root_env, depth_left - 1, out);
        } else if let Some((steps, fx_env)) =
            resolve_fx_preset_steps_in_envs(method, cur_env, root_env)
        {
            for step in steps {
                Self::collect_single_chain_step_stage(
                    &step.method,
                    fx_env,
                    root_env,
                    depth_left - 1,
                    out,
                );
            }
        } else {
            let m_low = method.to_ascii_lowercase();
            let m_canon = crate::audio_engine_bridge::resolve_canonical_module(&m_low);
            out.push((m_low, m_canon));
        }
    }

    #[must_use]
    fn match_preset_chain_stage(
        stages: &[(String, String)],
        stage_sel: &str,
    ) -> Option<(String, String)> {
        let (base, index_opt) = if let Some((b, idx_str)) = stage_sel.split_once('#') {
            let idx = match idx_str.parse::<usize>() {
                Ok(n) if n >= MIN_STAGE_INDEX => n,
                _ => return None,
            };
            (b, Some(idx))
        } else {
            (stage_sel, None)
        };
        if base.is_empty() {
            return None;
        }
        let base_low = base.to_ascii_lowercase();
        let target_canon = crate::audio_engine_bridge::resolve_canonical_module(&base_low);
        let is_band_specific = matches!(
            base_low.as_str(),
            "bpf" | "bandpass" | "band_pass" | "notch" | "bandreject" | "band_reject"
        );
        let matching: Vec<&(String, String)> = stages
            .iter()
            .filter(|(m_low, m_canon)| {
                *m_low == base_low
                    || (!is_band_specific && m_canon.eq_ignore_ascii_case(&target_canon))
            })
            .collect();
        if let Some(pos) = index_opt {
            matching
                .get(pos - MIN_STAGE_INDEX)
                .map(|&pair| pair.clone())
        } else {
            matching.last().map(|&pair| pair.clone())
        }
    }
}

#[must_use]
fn resolve_fx_preset_steps_in_env<'a>(
    method: &str,
    env: &'a Environment,
    depth_left: usize,
) -> Option<(&'a [FxStep], &'a Environment)> {
    let prefixed = alloc::format!("__fx_preset__{method}");
    if let Some(RuntimeValue::FxPreset { steps, .. }) =
        env.get(&prefixed).or_else(|| env.get(method))
    {
        return Some((steps.as_slice(), env));
    }
    if let Some((m_name, rest)) = method.split_once('.')
        && let Some(RuntimeValue::Module(m_env)) = env.get(m_name)
    {
        return resolve_fx_preset_steps_in_env(rest, m_env, depth_left.saturating_sub(1));
    }
    if depth_left == 0 {
        return None;
    }
    for (_, val) in env.frame_entries() {
        if let RuntimeValue::Module(m_env) = val
            && let Some(found) = resolve_fx_preset_steps_in_env(method, m_env, depth_left - 1)
        {
            return Some(found);
        }
    }
    None
}

#[must_use]
fn resolve_fx_preset_steps_in_envs<'a>(
    method: &str,
    cur_env: &'a Environment,
    root_env: &'a Environment,
) -> Option<(&'a [FxStep], &'a Environment)> {
    resolve_fx_preset_steps_in_env(method, cur_env, MAX_MODULE_FX_SEARCH_DEPTH)
        .or_else(|| resolve_fx_preset_steps_in_env(method, root_env, MAX_MODULE_FX_SEARCH_DEPTH))
}

#[must_use]
pub(super) fn find_matching_synth_def_body<'a>(
    formal_params: &[(String, Option<Expression>)],
    env: &'a Environment,
    depth_left: usize,
) -> Option<&'a [Statement]> {
    for (_, val) in env.frame_entries() {
        if let RuntimeValue::SynthDefinition { params, body, .. } = val
            && params.as_slice() == formal_params
        {
            return Some(body.as_slice());
        }
    }
    if depth_left == 0 {
        return None;
    }
    for (_, val) in env.frame_entries() {
        if let RuntimeValue::Module(m_env) = val
            && let Some(found) = find_matching_synth_def_body(formal_params, m_env, depth_left - 1)
        {
            return Some(found);
        }
    }
    None
}

#[must_use]
pub(super) fn stmts_mention_ident(stmts: &[Statement], target: &str) -> bool {
    stmts.iter().any(|stmt| stmt_mentions_ident(stmt, target))
}

#[must_use]
fn stmt_mentions_ident(stmt: &Statement, target: &str) -> bool {
    match stmt {
        Statement::GlobalSetting { value, .. }
        | Statement::ExpressionStatement {
            expression: value, ..
        }
        | Statement::Harmony { pattern: value, .. } => expr_mentions_ident(value, target),
        Statement::Declaration { init, config, .. } => {
            init.as_ref()
                .is_some_and(|e| expr_mentions_ident(e, target))
                || config
                    .as_ref()
                    .is_some_and(|m| m.values().any(|e| expr_mentions_ident(e, target)))
        }
        Statement::Assignment {
            target: lhs, value, ..
        } => expr_mentions_ident(lhs, target) || expr_mentions_ident(value, target),
        Statement::PipeStatement {
            source,
            destination,
            chain,
            ..
        } => {
            expr_mentions_ident(source, target)
                || expr_mentions_ident(destination, target)
                || chain.iter().any(|h| {
                    expr_mentions_ident(&h.source, target)
                        || expr_mentions_ident(&h.destination, target)
                })
        }
        Statement::LoopStatement { duration, body, .. } => {
            expr_mentions_ident(duration, target) || stmts_mention_ident(body, target)
        }
        Statement::FunctionDef { params, body, .. } => {
            !params.iter().any(|p| p == target) && stmts_mention_ident(body, target)
        }
        Statement::SynthDef { params, body, .. } => {
            params
                .iter()
                .any(|(_, d)| d.as_ref().is_some_and(|e| expr_mentions_ident(e, target)))
                || (!params.iter().any(|(p, _)| p == target) && stmts_mention_ident(body, target))
        }
        Statement::PresetDef { params, body, .. } => {
            let in_defs = params
                .iter()
                .any(|(_, d)| d.as_ref().is_some_and(|e| expr_mentions_ident(e, target)));
            if in_defs || params.iter().any(|(p, _)| p == target) {
                return in_defs;
            }
            match body {
                PresetBody::Instrument(e) => expr_mentions_ident(e, target),
                PresetBody::Fragment(steps) => steps.iter().any(|s| {
                    s.args.iter().any(|a| expr_mentions_ident(a, target))
                        || s.named_args
                            .values()
                            .any(|a| expr_mentions_ident(a, target))
                }),
            }
        }
        Statement::LegacyMacroDef { body, .. } => match body {
            MacroBody::Transform(e) => expr_mentions_ident(e, target),
            MacroBody::Block(b) => stmts_mention_ident(b, target),
        },
        Statement::Return { value, .. } => value
            .as_ref()
            .is_some_and(|e| expr_mentions_ident(e, target)),
        Statement::ModuleDef { body, .. } | Statement::TestBlock { body, .. } => {
            stmts_mention_ident(body, target)
        }
        Statement::Use { source, .. } => expr_mentions_ident(source, target),
        Statement::MacroDef(_)
        | Statement::UseSamplePack { .. }
        | Statement::AliasDirective { .. }
        | Statement::Song(_)
        | Statement::Mix(_)
        | Statement::Live(_) => false,
    }
}

#[must_use]
fn expr_mentions_ident(expr: &Expression, target: &str) -> bool {
    match expr {
        Expression::Identifier { name, .. } => name.as_str() == target,
        Expression::MemberAccess { object, .. }
        | Expression::UnaryExpression {
            argument: object, ..
        }
        | Expression::Probabilistic { expr: object, .. } => expr_mentions_ident(object, target),
        Expression::ArrayLiteral { elements, .. } => {
            elements.iter().any(|e| expr_mentions_ident(e, target))
        }
        Expression::ObjectLiteral { properties, .. } => {
            properties.values().any(|e| expr_mentions_ident(e, target))
        }
        Expression::BinaryExpression { left, right, .. }
        | Expression::Rand {
            min: left,
            max: right,
            ..
        } => expr_mentions_ident(left, target) || expr_mentions_ident(right, target),
        Expression::FunctionCall {
            args, named_args, ..
        } => {
            args.iter().any(|a| expr_mentions_ident(a, target))
                || named_args
                    .as_ref()
                    .is_some_and(|m| m.values().any(|v| expr_mentions_ident(v, target)))
        }
        Expression::MethodCall {
            object,
            args,
            named_args,
            ..
        } => {
            expr_mentions_ident(object, target)
                || args.iter().any(|a| expr_mentions_ident(a, target))
                || named_args
                    .as_ref()
                    .is_some_and(|m| m.values().any(|v| expr_mentions_ident(v, target)))
        }
        Expression::Block { statements, .. } => stmts_mention_ident(statements, target),
        Expression::Lambda { params, body, .. } => {
            !params.iter().any(|p| p == target) && expr_mentions_ident(body, target)
        }
        Expression::Choose {
            choices, weights, ..
        } => {
            choices.iter().any(|c| expr_mentions_ident(c, target))
                || weights
                    .as_ref()
                    .is_some_and(|ws| ws.iter().any(|w| expr_mentions_ident(w, target)))
        }
        Expression::ParamLock {
            target: inner,
            params,
            ..
        } => {
            expr_mentions_ident(inner, target)
                || params.values().any(|v| expr_mentions_ident(v, target))
        }
        Expression::Sweep {
            from,
            to,
            dur,
            curve,
            ..
        } => {
            expr_mentions_ident(from, target)
                || expr_mentions_ident(to, target)
                || dur.as_ref().is_some_and(|d| expr_mentions_ident(d, target))
                || curve
                    .as_ref()
                    .is_some_and(|c| expr_mentions_ident(c, target))
        }
        Expression::NumberLiteral { .. }
        | Expression::StringLiteral { .. }
        | Expression::NoteLiteral { .. }
        | Expression::RomanNumeral { .. }
        | Expression::SymbolTag { .. }
        | Expression::SliceTransform { .. } => false,
    }
}
