//! Sample URI resolution, generative builtins (`shuffle`, `prob`, `random_notes`, `drunk`),
//! time-scale blocks (`fast`, `slow`, `speed`, `every_nth`), and user-defined synth/fn dispatch.

use super::{
    CALLEE_FAST, CALLEE_SLOW, Environment, Evaluator, Expression, HashMap, KW_ROOT, KW_SCALE,
    RuntimeValue, String, ToString, Vec, parse_note, theory_melody, vec,
};
use crate::evaluator::decibels::{BindingUnit, set_binding_unit_in_env};

/// Known bundled library sample pack prefixes accepted for `@pack/...` URIs (`SPEC.md` §14.1).
/// Removed legacy doc prefixes `@breaks` and `@vocals` are intentionally absent.
const KNOWN_BUNDLED_SAMPLE_PACKS: &[&str] = &[
    "drums", "piano", "keys", "perc", "bass", "synth", "fx", "strings",
];

/// Reserved runtime sample URI namespaces (`@user/...`, `@voice/...`, `@resample/...`).
const RESERVED_SAMPLE_URI_NAMESPACES: &[&str] = &["user", "voice", "resample"];

impl Evaluator {
    fn validate_at_pack_sample_prefix(
        &mut self,
        trimmed: &str,
        rest: &str,
        loc: &crate::types::SourceLocation,
        env: &Environment,
    ) {
        let Some((pack, file_rest)) = rest.split_once('/') else {
            let diag = crate::types::Diagnostic::new(
                alloc::format!(
                    "Invalid sample pack path '{trimmed}'; expected '@pack/file.wav' or '@user/file.wav' (SPEC.md §14.1)."
                ),
                loc.line.max(1),
                loc.column.max(1),
                crate::evaluator::constants::SEVERITY_ERROR,
            )
            .with_code(crate::types::DiagnosticCode::MissingSampleFile);
            self.diagnostics.push(diag);
            return;
        };
        if pack.is_empty() || file_rest.trim().is_empty() {
            let diag = crate::types::Diagnostic::new(
                alloc::format!(
                    "Invalid sample pack path '{trimmed}'; pack name and file path must be non-empty (SPEC.md §14.1)."
                ),
                loc.line.max(1),
                loc.column.max(1),
                crate::evaluator::constants::SEVERITY_ERROR,
            )
            .with_code(crate::types::DiagnosticCode::MissingSampleFile);
            self.diagnostics.push(diag);
            return;
        }
        let is_known = RESERVED_SAMPLE_URI_NAMESPACES.contains(&pack)
            || KNOWN_BUNDLED_SAMPLE_PACKS.contains(&pack)
            || env.sample_packs().contains_key(pack)
            || self.sample_buffers.contains_key(trimmed);
        if !is_known {
            let diag = crate::types::Diagnostic::new(
                alloc::format!(
                    "Unknown sample pack '@{pack}' in '{trimmed}'; bundled packs are @drums, @piano, @keys, @perc, @bass, @synth, @fx, @strings (or use '@user/...' or a path relative to 'audio/', SPEC.md §14.1)."
                ),
                loc.line.max(1),
                loc.column.max(1),
                crate::evaluator::constants::SEVERITY_ERROR,
            )
            .with_code(crate::types::DiagnosticCode::MissingSampleFile);
            self.diagnostics.push(diag);
        }
    }

    pub(crate) fn resolve_sample_or_emit_diagnostic(
        &mut self,
        sample_path: &str,
        loc: &crate::types::SourceLocation,
        env: &Environment,
    ) -> String {
        let trimmed = sample_path.trim();
        if let Some(rest) = trimmed.strip_prefix('@') {
            self.validate_at_pack_sample_prefix(trimmed, rest, loc, env);
            return crate::asset_resolver::resolve_sample_uri(trimmed, env);
        }
        if trimmed.starts_with("http://")
            || trimmed.starts_with("https://")
            || trimmed.starts_with("user://")
            || trimmed.starts_with("tona://")
            || trimmed.starts_with("github:")
        {
            return crate::asset_resolver::resolve_sample_uri(trimmed, env);
        }

        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        {
            const MAX_SAMPLE_ANCESTOR_DEPTH: usize = 2;
            let mut all_searched: alloc::vec::Vec<std::path::PathBuf> = alloc::vec::Vec::new();
            for dir in self.source_dir_stack.iter().rev() {
                match crate::asset_resolver::resolve_relative_sample_path(
                    trimmed,
                    Some(dir.as_path()),
                ) {
                    Ok(found) => return found,
                    Err(searched) => {
                        for p in searched {
                            if !all_searched.contains(&p) {
                                all_searched.push(p);
                            }
                        }
                    }
                }
                let mut anc_opt = dir.parent();
                for _ in 0..MAX_SAMPLE_ANCESTOR_DEPTH {
                    let Some(anc) = anc_opt else {
                        break;
                    };
                    match crate::asset_resolver::resolve_relative_sample_path(trimmed, Some(anc)) {
                        Ok(found) => return found,
                        Err(searched) => {
                            for p in searched {
                                if !all_searched.contains(&p) {
                                    all_searched.push(p);
                                }
                            }
                        }
                    }
                    anc_opt = anc.parent();
                }
            }
            if self.source_dir_stack.is_empty() {
                match crate::asset_resolver::resolve_relative_sample_path(trimmed, None) {
                    Ok(found) => return found,
                    Err(searched) => all_searched = searched,
                }
            }
            let searched_str = all_searched
                .iter()
                .map(|p| p.display().to_string())
                .collect::<alloc::vec::Vec<_>>()
                .join(", ");
            let msg = alloc::format!(
                "Sample file '{trimmed}' not found. Searched paths: [{searched_str}]"
            );
            let diag = crate::types::Diagnostic::new(
                msg,
                loc.line,
                loc.column,
                crate::evaluator::constants::SEVERITY_ERROR,
            )
            .with_code(crate::types::DiagnosticCode::MissingSampleFile);
            self.diagnostics.push(diag);
            trimmed.to_string()
        }

        #[cfg(any(not(feature = "std"), target_arch = "wasm32"))]
        {
            if trimmed.is_empty() {
                let diag = crate::types::Diagnostic::new(
                    alloc::string::String::from("Sample file path cannot be empty"),
                    loc.line,
                    loc.column,
                    crate::evaluator::constants::SEVERITY_ERROR,
                )
                .with_code(crate::types::DiagnosticCode::MissingSampleFile);
                self.diagnostics.push(diag);
            }
            trimmed.to_string()
        }
    }

    pub(crate) fn eval_builtin_shuffle(
        &mut self,
        args: &[Expression],
        env: &mut Environment,
    ) -> RuntimeValue {
        if let Some(first) = args.first() {
            let val = self.eval_expression(first, env);
            if let RuntimeValue::Array(mut items) = val {
                let n = items.len();
                for i in 0..n {
                    let j = self.rng.gen_range(0, n);
                    items.swap(i, j);
                }
                return RuntimeValue::Array(items);
            }
        }
        RuntimeValue::Array(Vec::new())
    }

    pub(crate) fn eval_builtin_prob(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let prob = if let Some(p_expr) = args.first() {
            self.eval_expression(p_expr, env).as_f64()
        } else if let Some(p) = named_args.and_then(|n| n.get("prob").or_else(|| n.get("chance"))) {
            self.eval_expression(p, env).as_f64()
        } else {
            0.5
        };
        let is_true = self.rng.gen_bool(prob.clamp(0.0, 1.0));
        if let Some(if_true_expr) = args.get(1) {
            if is_true {
                return self.eval_expression(if_true_expr, env);
            } else if let Some(if_false_expr) = args.get(2) {
                return self.eval_expression(if_false_expr, env);
            }
            return RuntimeValue::Bool(false);
        }
        RuntimeValue::Bool(is_true)
    }

    pub(crate) fn eval_builtin_random_notes(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let count = if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64() as usize
        } else {
            8
        };
        let root = if let Some(r) = named_args.and_then(|n| n.get(KW_ROOT)) {
            match r {
                Expression::Identifier { name, .. } => name.to_string(),
                Expression::StringLiteral { value, .. } => value.clone(),
                _ => {
                    let v = self.eval_expression(r, env);
                    match v {
                        RuntimeValue::Str(s) => s,
                        RuntimeValue::Number(m) => {
                            let note_names = [
                                "C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B",
                            ];
                            let idx = (m.round() as usize) % 12;
                            note_names[idx].to_string()
                        }
                        _ => self.root.clone(),
                    }
                }
            }
        } else {
            self.root.clone()
        };
        let scale = if let Some(s) = named_args.and_then(|n| n.get(KW_SCALE)) {
            match s {
                Expression::Identifier { name, .. } => name.to_string(),
                Expression::StringLiteral { value, .. } => value.clone(),
                _ => self.eval_expression(s, env).as_str(),
            }
        } else {
            self.scale.clone()
        };
        let octave =
            if let Some(o) = named_args.and_then(|n| n.get("octave").or_else(|| n.get("oct"))) {
                self.eval_expression(o, env).as_f64() as i32
            } else {
                2
            };
        theory_melody::eval_random_scale_notes(&root, &scale, octave, count, &mut self.rng)
    }

    pub(crate) fn eval_builtin_drunk(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let start_val = if let Some(first) = args.first() {
            let v = self.eval_expression(first, env);
            match v {
                RuntimeValue::Number(m) => m,
                RuntimeValue::Str(s) => parse_note(&s).map_or(60.0, |n| n.midi),
                _ => 60.0,
            }
        } else {
            60.0
        };
        let count = if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64() as usize
        } else {
            16
        };
        let step_size = if let Some(named_step) =
            named_args.and_then(|n| n.get("step").or_else(|| n.get("step_size")))
        {
            self.eval_expression(named_step, env).as_f64() as i32
        } else {
            2
        };
        theory_melody::eval_drunk_walk(
            &self.root,
            &self.scale,
            start_val,
            count,
            step_size,
            &mut self.rng,
        )
    }

    pub(crate) fn eval_builtin_random_rhythm(
        &mut self,
        args: &[Expression],
        env: &mut Environment,
    ) -> RuntimeValue {
        let hits = if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64() as usize
        } else {
            4
        };
        let steps = if let Some(second) = args.get(1) {
            self.eval_expression(second, env).as_f64() as usize
        } else {
            16
        };
        let mut pattern = vec![false; steps];
        let mut placed = 0;
        while placed < hits.min(steps) {
            let idx = self.rng.gen_range(0, steps);
            if !pattern[idx] {
                pattern[idx] = true;
                placed += 1;
            }
        }
        RuntimeValue::Pattern(pattern)
    }

    pub(crate) fn eval_builtin_double_time(
        &mut self,
        callee_lower: &str,
        args: &[Expression],
        env: &mut Environment,
    ) -> RuntimeValue {
        let factor = if callee_lower == CALLEE_FAST {
            if let Some(first) = args.first() {
                self.eval_expression(first, env).as_f64()
            } else {
                2.0
            }
        } else {
            2.0
        };
        let prev_scale = self.current_time_scale;
        self.current_time_scale *= factor;
        if let Some(action) = args.last() {
            self.eval_expression(action, env);
        }
        self.current_time_scale = prev_scale;
        RuntimeValue::Bool(true)
    }

    pub(crate) fn eval_builtin_half_time(
        &mut self,
        callee_lower: &str,
        args: &[Expression],
        env: &mut Environment,
    ) -> RuntimeValue {
        let factor = if callee_lower == CALLEE_SLOW {
            if let Some(first) = args.first() {
                self.eval_expression(first, env).as_f64()
            } else {
                2.0
            }
        } else {
            2.0
        };
        let prev_scale = self.current_time_scale;
        self.current_time_scale /= factor;
        if let Some(action) = args.last() {
            self.eval_expression(action, env);
        }
        self.current_time_scale = prev_scale;
        RuntimeValue::Bool(true)
    }

    pub(crate) fn eval_builtin_speed(
        &mut self,
        args: &[Expression],
        env: &mut Environment,
    ) -> RuntimeValue {
        let factor = if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64()
        } else {
            1.0
        };
        let prev_scale = self.current_time_scale;
        self.current_time_scale *= factor;
        if let Some(action) = args.last() {
            self.eval_expression(action, env);
        }
        self.current_time_scale = prev_scale;
        RuntimeValue::Bool(true)
    }

    pub(crate) fn eval_builtin_every_nth(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let interval = if let Some(first) = args.first() {
            self.eval_expression(first, env).as_f64()
        } else if let Some(n) = named_args.and_then(|n| {
            n.get("n")
                .or_else(|| n.get("bars"))
                .or_else(|| n.get("beats"))
        }) {
            self.eval_expression(n, env).as_f64()
        } else {
            4.0
        };
        let dur = self.current_section_duration.unwrap_or(32.0);
        let prev_offset = self.current_loop_offset;
        let mut current = interval;
        // Drive iteration with an integer count (avoids a float `while` condition)
        // while preserving the exact accumulated `current` offset values.
        let interval_count = if interval > 0.0 {
            (dur / interval).ceil() as u64
        } else {
            0
        };
        for _ in 1..interval_count {
            self.current_loop_offset = prev_offset + current;
            if let Some(action) = args.last() {
                self.eval_expression(action, env);
            }
            current += interval;
        }
        self.current_loop_offset = prev_offset;
        RuntimeValue::Bool(true)
    }

    pub(crate) fn check_and_enter_call(&mut self, name: &str) -> bool {
        const MAX_CALL_DEPTH: usize = 64;
        if self.call_depth >= MAX_CALL_DEPTH {
            let loc = self.current_call_loc.clone();
            self.diagnostics.push(crate::types::Diagnostic::new(
                alloc::format!(
                    "Maximum recursion depth ({MAX_CALL_DEPTH}) exceeded while evaluating '{name}'"
                ),
                loc.line.max(1),
                loc.column.max(1),
                crate::types::constants::SEVERITY_ERROR,
            ));
            return false;
        }
        self.call_depth += 1;
        true
    }

    fn eval_macro_body_unchecked(
        &mut self,
        body: &crate::types::MacroBody,
        env: &mut Environment,
    ) -> RuntimeValue {
        match body {
            crate::types::MacroBody::Transform(expr) => self.eval_expression(expr, env),
            crate::types::MacroBody::Block(stmts) => {
                for stmt in stmts {
                    self.eval_statement(stmt, env);
                }
                RuntimeValue::Bool(true)
            }
        }
    }

    pub(crate) fn eval_macro_expansion(
        &mut self,
        name: &str,
        body: &crate::types::MacroBody,
        env: &mut Environment,
    ) -> RuntimeValue {
        if !self.check_and_enter_call(name) {
            return RuntimeValue::Number(0.0);
        }
        let res = self.eval_macro_body_unchecked(body, env);
        self.call_depth = self.call_depth.saturating_sub(1);
        res
    }

    fn eval_synth_def_call(
        &mut self,
        def_name: String,
        params: alloc::vec::Vec<(String, Option<Expression>)>,
        body: alloc::vec::Vec<crate::types::Statement>,
        lexical_env: Option<alloc::rc::Rc<Environment>>,
        ctx: CallInvocationCtx<'_>,
    ) -> RuntimeValue {
        let CallInvocationCtx {
            callee,
            args,
            named_args,
            caller_env,
            module_env_opt,
        } = ctx;
        let self_val = RuntimeValue::SynthDefinition {
            name: def_name.clone(),
            params: params.clone(),
            body: body.clone(),
            lexical_env: lexical_env.clone(),
        };
        let nodes_before: hashbrown::HashSet<String> = self.nodes.keys().cloned().collect();
        let mut eval_def_env = if let Some(ref lex_env) = lexical_env {
            if caller_env.has_ancestor_frame(lex_env) {
                caller_env.enclosing_root_scope()
            } else {
                (**lex_env).clone()
            }
        } else {
            caller_env.enclosing_root_scope()
        };
        if let Some(mod_env) = module_env_opt
            && !eval_def_env.has_ancestor_frame(mod_env)
        {
            for (k, v) in mod_env.local_frame_entries() {
                eval_def_env.set(k.to_string(), v.clone());
            }
        }
        let mut arg_env_opt: Option<Environment> = module_env_opt.and_then(|mod_env| {
            let mut extra = Vec::new();
            for (k, v) in mod_env.local_frame_entries() {
                if !caller_env.contains(k) {
                    extra.push((k.to_string(), v.clone()));
                }
            }
            (!extra.is_empty()).then(|| {
                let mut child = caller_env.child_scope_with_capacity(extra.len());
                for (k, v) in extra {
                    child.set(k, v);
                }
                child
            })
        });
        let mut bound_args = Vec::with_capacity(params.len());
        for (i, (p_name, default_expr)) in params.iter().enumerate() {
            let (arg_val, unit) = if let Some(named) = named_args.and_then(|n| {
                n.get(p_name).or_else(|| {
                    n.iter()
                        .find(|(k, _)| {
                            crate::evaluator::strict_diagnostics::resolve_synth_preset_formal_name(
                                &params, k,
                            ) == Some(p_name.as_str())
                        })
                        .map(|(_, v)| v)
                })
            }) {
                let eff_caller: &mut Environment = arg_env_opt.as_mut().unwrap_or(&mut *caller_env);
                let unit = BindingUnit::of_expr(named, eff_caller);
                (self.eval_expression(named, eff_caller), unit)
            } else if let Some(pos) = args.get(i) {
                let eff_caller: &mut Environment = arg_env_opt.as_mut().unwrap_or(&mut *caller_env);
                let unit = BindingUnit::of_expr(pos, eff_caller);
                (self.eval_expression(pos, eff_caller), unit)
            } else if let Some(def) = default_expr {
                let unit = BindingUnit::of_expr(def, &eval_def_env);
                (self.eval_expression(def, &mut eval_def_env), unit)
            } else {
                (RuntimeValue::Number(0.0), BindingUnit::Plain)
            };
            bound_args.push((p_name.clone(), arg_val, unit));
        }
        let mut local_env = eval_def_env.child_scope_with_capacity(bound_args.len() * 2 + 1);
        if !def_name.is_empty() && !eval_def_env.contains(&def_name) {
            local_env.set(def_name, self_val);
        }
        for (p_name, arg_val, unit) in bound_args {
            local_env.set(p_name.clone(), arg_val);
            set_binding_unit_in_env(&p_name, unit, &mut local_env);
        }
        for stmt in &body {
            self.eval_statement(stmt, &mut local_env);
        }
        let newly_created: Vec<String> = self
            .nodes
            .keys()
            .filter(|k| !nodes_before.contains(*k))
            .cloned()
            .collect();
        let root_gen = newly_created
            .iter()
            .find(|id| {
                self.nodes.get(*id).is_some_and(|cfg| {
                    crate::evaluator::routing_graph::is_generator_module(&cfg.module_type)
                })
            })
            .cloned()
            .or_else(|| newly_created.first().cloned())
            .unwrap_or_else(|| callee.to_string());

        let eff_override_env: &mut Environment = arg_env_opt.as_mut().unwrap_or(&mut *caller_env);
        self.apply_definition_root_overrides_with_body(
            &root_gen,
            &params,
            &body,
            named_args,
            eff_override_env,
        );
        RuntimeValue::NodeRef(root_gen)
    }

    fn eval_user_function_call(
        &mut self,
        params: alloc::vec::Vec<String>,
        body: alloc::vec::Vec<crate::types::Statement>,
        lexical_env: Option<alloc::rc::Rc<Environment>>,
        ctx: CallInvocationCtx<'_>,
    ) -> RuntimeValue {
        let CallInvocationCtx {
            callee,
            args,
            named_args,
            caller_env,
            module_env_opt,
        } = ctx;
        let self_val = RuntimeValue::Function {
            params: params.clone(),
            body: body.clone(),
            lexical_env: lexical_env.clone(),
        };
        let mut fn_base_env = if let Some(ref lex_env) = lexical_env {
            if caller_env.has_ancestor_frame(lex_env) {
                caller_env.enclosing_root_scope()
            } else {
                (**lex_env).clone()
            }
        } else {
            caller_env.enclosing_root_scope()
        };
        if let Some(mod_env) = module_env_opt
            && !fn_base_env.has_ancestor_frame(mod_env)
        {
            for (k, v) in mod_env.local_frame_entries() {
                fn_base_env.set(k.to_string(), v.clone());
            }
        }
        let mut fn_ctx = CallInvocationCtx {
            callee,
            args,
            named_args,
            caller_env,
            module_env_opt,
        };
        let bound_args = self.validate_and_bind_user_callable_args(&params, &mut fn_ctx, false);
        let mut local_env = fn_base_env.child_scope_with_capacity(bound_args.len() + 1);
        if !callee.is_empty()
            && !params.iter().any(|p| p == callee)
            && !fn_base_env.contains(callee)
        {
            local_env.set(callee.to_string(), self_val);
        }
        for bound in bound_args {
            bound.bind_in(&mut local_env);
        }
        let mut last_val: Option<RuntimeValue> = None;
        for stmt in &body {
            if let crate::types::Statement::Return { value, .. } = stmt {
                return if let Some(expr) = value {
                    self.eval_expression(expr, &mut local_env)
                } else {
                    RuntimeValue::Bool(true)
                };
            }
            if let Some(val) = self.eval_statement(stmt, &mut local_env) {
                last_val = Some(val);
            }
        }
        last_val.unwrap_or(RuntimeValue::Bool(true))
    }

    fn validate_and_bind_user_callable_args(
        &mut self,
        params: &[String],
        ctx: &mut CallInvocationCtx<'_>,
        require_all_params: bool,
    ) -> Vec<BoundArgument> {
        let display_name = if ctx.callee.is_empty() {
            "anonymous function"
        } else {
            ctx.callee
        };
        let call_loc = self.current_call_loc.clone();
        if ctx.args.len() > params.len() {
            let extra_loc = ctx
                .args
                .get(params.len())
                .map_or(&call_loc, Expression::location);
            self.emit_strict_diag(
                alloc::format!(
                    "Too many positional arguments in call to '{display_name}': expected {}, got {}.",
                    params.len(),
                    ctx.args.len()
                ),
                extra_loc.line,
                extra_loc.column,
                crate::types::constants::SEVERITY_ERROR,
                None,
                None,
            );
        }
        if let Some(n_map) = ctx.named_args {
            for (k, v_expr) in n_map {
                let k_loc = v_expr.location();
                if let Some(param_idx) = params.iter().position(|p| p == k) {
                    if param_idx < ctx.args.len() {
                        self.emit_strict_diag(
                            alloc::format!(
                                "Duplicate argument for parameter '{k}' in call to '{display_name}' (already provided positionally)."
                            ),
                            k_loc.line,
                            k_loc.column,
                            crate::types::constants::SEVERITY_ERROR,
                            None,
                            None,
                        );
                    }
                } else {
                    self.emit_strict_diag(
                        alloc::format!(
                            "Unknown keyword argument '{k}' in call to '{display_name}'."
                        ),
                        k_loc.line,
                        k_loc.column,
                        crate::types::constants::SEVERITY_ERROR,
                        None,
                        None,
                    );
                }
            }
        }
        let mut bound_args = Vec::with_capacity(params.len());
        for (i, p_name) in params.iter().enumerate() {
            let supplied = ctx
                .named_args
                .and_then(|n| n.get(p_name))
                .or_else(|| ctx.args.get(i));
            let (arg_val, unit) = if let Some(expr) = supplied {
                let unit = BindingUnit::of_expr(expr, ctx.caller_env);
                (self.eval_expression(expr, ctx.caller_env), unit)
            } else {
                if require_all_params {
                    self.emit_strict_diag(
                        alloc::format!(
                            "Missing required argument '{p_name}' in call to '{display_name}'."
                        ),
                        call_loc.line,
                        call_loc.column,
                        crate::types::constants::SEVERITY_ERROR,
                        None,
                        None,
                    );
                }
                (RuntimeValue::Number(0.0), BindingUnit::Plain)
            };
            bound_args.push(BoundArgument {
                name: p_name.clone(),
                value: arg_val,
                unit,
            });
        }
        bound_args
    }

    pub(crate) fn eval_user_callable(
        &mut self,
        callee: &str,
        func: RuntimeValue,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        caller_env: &mut Environment,
        module_env_opt: Option<&Environment>,
    ) -> Option<RuntimeValue> {
        if !matches!(
            func,
            RuntimeValue::SynthDefinition { .. }
                | RuntimeValue::Lambda { .. }
                | RuntimeValue::Function { .. }
                | RuntimeValue::Macro { .. }
        ) {
            return None;
        }
        if !self.check_and_enter_call(callee) {
            return Some(RuntimeValue::Number(0.0));
        }
        let mut ctx = CallInvocationCtx {
            callee,
            args,
            named_args,
            caller_env,
            module_env_opt,
        };
        let result = match func {
            RuntimeValue::SynthDefinition {
                name,
                params,
                body,
                lexical_env,
            } => self.eval_synth_def_call(name, params, body, lexical_env, ctx),
            RuntimeValue::Lambda {
                params,
                body,
                env: lambda_env,
            } => {
                let self_val = RuntimeValue::Lambda {
                    params: params.clone(),
                    body: body.clone(),
                    env: lambda_env.clone(),
                };
                let bound_args = self.validate_and_bind_user_callable_args(&params, &mut ctx, true);
                let mut local_env = lambda_env.child_scope_with_capacity(bound_args.len() + 1);
                if !ctx.callee.is_empty() && !params.iter().any(|p| p == ctx.callee) {
                    local_env.set(ctx.callee.to_string(), self_val);
                }
                for bound in bound_args {
                    bound.bind_in(&mut local_env);
                }
                self.eval_expression(&body, &mut local_env)
            }
            RuntimeValue::Function {
                params,
                body,
                lexical_env,
            } => self.eval_user_function_call(params, body, lexical_env, ctx),
            RuntimeValue::Macro { body } => self.eval_macro_body_unchecked(&body, ctx.caller_env),
            _ => RuntimeValue::Number(0.0),
        };
        self.call_depth = self.call_depth.saturating_sub(1);
        Some(result)
    }

    pub(crate) fn try_eval_user_defined(
        &mut self,
        callee: &str,
        callee_lower: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> Option<RuntimeValue> {
        let is_uppercase_module_ctor = callee
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_uppercase())
            && crate::audio_engine_bridge::is_known_audio_module(callee);
        if !args.is_empty()
            && !is_uppercase_module_ctor
            && let Some(RuntimeValue::NodeRef(_)) = env.get(callee)
        {
            let first_lit_str = match args.first() {
                Some(Expression::StringLiteral { value, .. }) => Some(value.as_str()),
                _ => None,
            };
            if crate::evaluator::routing_graph::resolve_external_plugin_constructor(
                "",
                callee,
                first_lit_str,
            )
            .is_none()
            {
                let ident_expr = Expression::Identifier {
                    name: crate::types::CompactIdent::new(callee),
                    loc: self.current_call_loc.clone(),
                };
                return Some(self.eval_method_call(&ident_expr, "play", args, named_args, env));
            }
        }
        let clean = callee.trim_start_matches('#').trim_start_matches(':');
        let resolved = env.resolve_symbol(clean);
        let func = env
            .get(callee)
            .or_else(|| env.get(callee_lower))
            .or_else(|| env.get(resolved))
            .cloned()?;
        self.eval_user_callable(callee, func, args, named_args, env, None)
    }
}

/// One argument bound to a parameter of a user `fn` or lambda, with the unit it was written in.
struct BoundArgument {
    name: String,
    value: RuntimeValue,
    unit: BindingUnit,
}

impl BoundArgument {
    /// Binds the value and its unit tag in the callee scope, so `wobble(1/8)` reaching
    /// `Lfo(rate: rate)` and `level(-6db)` reaching `.gain(amount)` convert like the literals.
    fn bind_in(self, env: &mut Environment) {
        set_binding_unit_in_env(&self.name, self.unit, env);
        env.set(self.name, self.value);
    }
}

struct CallInvocationCtx<'a> {
    callee: &'a str,
    args: &'a [Expression],
    named_args: Option<&'a HashMap<String, Expression>>,
    caller_env: &'a mut Environment,
    module_env_opt: Option<&'a Environment>,
}

#[cfg(test)]
mod tests {
    use crate::compile;

    #[test]
    fn test_builtin_assert_and_assert_eq_pass_and_fail() {
        let ok_res = compile(
            r#"x = 42
assert(x == 42)
assert_eq(x, 42)"#,
        );
        assert!(ok_res.diagnostics.iter().all(|d| d.severity != "error"));

        let fail_res = compile(r#"assert_eq(1, 2, "mismatch");"#);
        assert!(
            fail_res
                .diagnostics
                .iter()
                .any(|d| d.message.contains("assert_eq failed"))
        );
    }
}
