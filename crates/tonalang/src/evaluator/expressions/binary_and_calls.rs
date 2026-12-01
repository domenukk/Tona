//! Binary operator, comparison/routing operator, and built-in function call evaluation.

use super::{
    CALLEE_AT, CALLEE_AUTOMATE, CALLEE_BPM_RAMP, CALLEE_CHANCE_BLOCK, CALLEE_DOUBLE_TIME,
    CALLEE_EVERY_N, CALLEE_EVERY_NTH, CALLEE_FAST, CALLEE_HALF_TIME, CALLEE_KIT, CALLEE_MAYBE,
    CALLEE_RAND_NOTES, CALLEE_RAND_RHYTHM, CALLEE_RANDOM_NOTES, CALLEE_RANDOM_RHYTHM,
    CALLEE_SCRAMBLE, CALLEE_SECTION, CALLEE_SHUFFLE, CALLEE_SLOW, CALLEE_SPEED, CALLEE_TEMPO_RAMP,
    CALLEE_TRANSITION, CALLEE_USE, DEFAULT_NOTE_GATE, Environment, Evaluator, Expression, HashMap,
    KW_EVERY, LogicalOperator, METHOD_DRUNK, METHOD_RAMP, METHOD_SWEEP, MODULE_LFO, RuntimeValue,
    String, ToString, Vec, parse_note, transpose_pattern_value, values, values_are_equal, vec,
};

impl Evaluator {
    /// Evaluates binary expressions: arithmetic, comparison, array ops, routing.
    pub(crate) fn eval_binary_expression(
        &mut self,
        operator: &str,
        left: &Expression,
        right: &Expression,
        env: &mut Environment,
    ) -> RuntimeValue {
        if let Some(short_circuit) = LogicalOperator::from_symbol(operator) {
            let lhs_truthy = self.eval_expression(left, env).is_truthy();
            let result = match short_circuit {
                LogicalOperator::And => lhs_truthy && self.eval_expression(right, env).is_truthy(),
                LogicalOperator::Or => lhs_truthy || self.eval_expression(right, env).is_truthy(),
            };
            return RuntimeValue::Bool(result);
        }
        // Support piping any generator or effect chain directly into a cached `resample(...)`
        // or `Sample(bars: 1, slices: 8)` (`source > resample(1bar, slices: 8)` / `source > Sample(bars: 1, slices: 8)`).
        if operator == ">"
            && let Expression::FunctionCall {
                callee,
                args,
                named_args,
                ..
            } = right
            && Self::is_piped_resample_or_sample_sink(callee, args, named_args.as_ref())
        {
            let nodes_before: hashbrown::HashSet<String> = self.nodes.keys().cloned().collect();
            let l_val = self.eval_expression(left, env);
            if let RuntimeValue::NodeRef(src_id) = l_val {
                return self.eval_piped_resample_sink(
                    &src_id,
                    &nodes_before,
                    args,
                    named_args.as_ref(),
                    env,
                );
            }
        }
        let l_val = self.eval_expression(left, env);
        let r_val = self.eval_expression(right, env);
        if operator == "*" {
            if let RuntimeValue::Array(arr) = &l_val {
                let count = r_val.as_f64().max(1.0) as usize;
                let mut repeated = Vec::with_capacity(arr.len() * count);
                for _ in 0..count {
                    repeated.extend_from_slice(arr);
                }
                return RuntimeValue::Array(repeated);
            }
            if matches!(l_val, RuntimeValue::SliceTransform { .. }) {
                let count = r_val.as_f64().max(1.0) as usize;
                return RuntimeValue::Array(vec![l_val; count]);
            }
            if let Expression::NoteLiteral { midi, .. } = *left {
                let count = r_val.as_f64().max(1.0) as usize;
                let repeated = vec![RuntimeValue::Number(midi); count];
                return RuntimeValue::Array(repeated);
            }
            if let Expression::Identifier { ref name, .. } = *left {
                // A bound *numeric* variable multiplies arithmetically (e.g. `let base = 60;
                // bpm: base*2` → 120), even when its name is spelled like a bare note letter
                // (SPEC §0.1 Law 3: lowercase = binding). We must therefore consult the already
                // evaluated `l_val` FIRST: only reinterpret the identifier as a pitch (voice-repeat)
                // or schedule repeated voice hits when it did NOT resolve to a Number. Otherwise a
                // numeric var named like a note (`let a = 4; bpm: a*2`) would be silently turned
                // into a pitch Array and yield 0.0 — the SPEC §0.1 Law 3 / R2 no-silent-failure
                // violation tracked as M-1. A genuine voice/node name (`kick*4`) resolves to a
                // NodeRef or unbound identifier string, so it still voice-repeats via this branch.
                if !matches!(l_val, RuntimeValue::Number(_)) {
                    if matches!(name.as_str(), "_" | "." | "~" | "rest") {
                        let count = r_val.as_f64().max(1.0) as usize;
                        return RuntimeValue::Array(vec![
                            RuntimeValue::Str(name.to_string());
                            count
                        ]);
                    }
                    if let Some(note_info) = parse_note(name) {
                        let count = r_val.as_f64().max(1.0) as usize;
                        let repeated = vec![RuntimeValue::Number(note_info.midi); count];
                        return RuntimeValue::Array(repeated);
                    }
                    return self.eval_multiply_identifier(name, &r_val);
                }
            }
        }
        if operator == "->" || operator == "~" {
            let l_str = match left {
                Expression::NoteLiteral { note, .. } => note.clone(),
                Expression::Identifier { name, .. } => name.to_string(),
                Expression::StringLiteral { value, .. } => value.clone(),
                _ => l_val.as_str(),
            };
            let r_str = match right {
                Expression::NoteLiteral { note, .. } => note.clone(),
                Expression::Identifier { name, .. } => name.to_string(),
                Expression::StringLiteral { value, .. } => value.clone(),
                _ => r_val.as_str(),
            };
            let glide_str = RuntimeValue::Str(alloc::format!("{l_str}->{r_str}"));
            let mut merged_params = HashMap::new();
            if let RuntimeValue::ParamLocked { params, .. } = &l_val {
                for (k, v) in params {
                    merged_params.insert(k.clone(), v.clone());
                }
            }
            if let RuntimeValue::ParamLocked { params, .. } = &r_val {
                for (k, v) in params {
                    merged_params.insert(k.clone(), v.clone());
                }
            }
            if merged_params.is_empty() {
                return glide_str;
            }
            return RuntimeValue::ParamLocked {
                base: alloc::boxed::Box::new(glide_str),
                params: merged_params,
            };
        }
        if operator == "+"
            && let (RuntimeValue::Array(arr1), RuntimeValue::Array(arr2)) = (&l_val, &r_val)
        {
            let mut combined = Vec::with_capacity(arr1.len() + arr2.len());
            combined.extend_from_slice(arr1);
            combined.extend_from_slice(arr2);
            return RuntimeValue::Array(combined);
        }
        if (operator == "+" || operator == "-")
            && let RuntimeValue::Array(arr) = &l_val
        {
            let shift = if operator == "+" {
                r_val.as_f64()
            } else {
                -r_val.as_f64()
            };
            let transposed: Vec<RuntimeValue> = arr
                .iter()
                .map(|item| transpose_pattern_value(item, shift))
                .collect();
            return RuntimeValue::Array(transposed);
        }
        if operator == "%"
            && let RuntimeValue::Array(arr) = &l_val
        {
            let n_beats = r_val.as_f64();
            if !arr.is_empty() && n_beats > 0.0 {
                let per_step_dur = n_beats / (arr.len() as f64);
                let scaled: Vec<RuntimeValue> = arr
                    .iter()
                    .map(|item| {
                        let mut p_map = HashMap::new();
                        p_map.insert("step_dur".to_string(), RuntimeValue::Number(per_step_dur));
                        p_map.insert(
                            "duration".to_string(),
                            RuntimeValue::Number(per_step_dur * DEFAULT_NOTE_GATE),
                        );
                        p_map.insert(
                            "polyrhythm_beats".to_string(),
                            RuntimeValue::Number(n_beats),
                        );
                        if let RuntimeValue::ParamLocked { base, params } = item {
                            let mut merged = params.clone();
                            merged
                                .insert("step_dur".to_string(), RuntimeValue::Number(per_step_dur));
                            merged.insert(
                                "duration".to_string(),
                                RuntimeValue::Number(per_step_dur * DEFAULT_NOTE_GATE),
                            );
                            merged.insert(
                                "polyrhythm_beats".to_string(),
                                RuntimeValue::Number(n_beats),
                            );
                            RuntimeValue::ParamLocked {
                                base: base.clone(),
                                params: merged,
                            }
                        } else {
                            RuntimeValue::ParamLocked {
                                base: alloc::boxed::Box::new(item.clone()),
                                params: p_map,
                            }
                        }
                    })
                    .collect();
                return RuntimeValue::Array(scaled);
            }
        }
        if operator == "/" {
            if let RuntimeValue::Array(arr) = &l_val {
                let denom = r_val.as_f64();
                if !arr.is_empty() && denom > 0.0 {
                    let is_triplet = matches!(
                        right,
                        Expression::NumberLiteral { unit: Some(u), .. }
                            if u.eq_ignore_ascii_case("t") || u.eq_ignore_ascii_case("triplet")
                    );
                    let per_step_dur = (4.0 / denom) * if is_triplet { 2.0 / 3.0 } else { 1.0 };
                    let mut total_beats = 0.0_f64;
                    let step_span_key = crate::parser::patterns::PARAM_STEP_SPAN;
                    let scaled: Vec<RuntimeValue> = arr
                        .iter()
                        .map(|item| {
                            let explicit_beats = match item {
                                RuntimeValue::ParamLocked { params, .. }
                                    if !params.contains_key(step_span_key)
                                        && !params.contains_key("step_dur") =>
                                {
                                    params
                                        .get("duration")
                                        .or_else(|| params.get("dur"))
                                        .map(RuntimeValue::as_f64)
                                        .filter(|d| d.is_finite() && *d > 0.0)
                                }
                                _ => None,
                            };
                            total_beats += explicit_beats.unwrap_or(per_step_dur);
                            let mut p_map = HashMap::new();
                            p_map
                                .insert("step_dur".to_string(), RuntimeValue::Number(per_step_dur));
                            if let Some(eb) = explicit_beats {
                                p_map.insert(
                                    step_span_key.to_string(),
                                    RuntimeValue::Number(eb / per_step_dur),
                                );
                                p_map.insert("duration".to_string(), RuntimeValue::Number(eb));
                            } else {
                                p_map.insert(
                                    "duration".to_string(),
                                    RuntimeValue::Number(per_step_dur * DEFAULT_NOTE_GATE),
                                );
                            }
                            if let RuntimeValue::ParamLocked { base, params } = item {
                                let mut merged = params.clone();
                                merged.extend(p_map);
                                RuntimeValue::ParamLocked {
                                    base: base.clone(),
                                    params: merged,
                                }
                            } else {
                                RuntimeValue::ParamLocked {
                                    base: alloc::boxed::Box::new(item.clone()),
                                    params: p_map,
                                }
                            }
                        })
                        .collect();
                    let scaled_with_total: Vec<RuntimeValue> = scaled
                        .into_iter()
                        .map(|mut item| {
                            if let RuntimeValue::ParamLocked { ref mut params, .. } = item {
                                params.insert(
                                    "polyrhythm_beats".to_string(),
                                    RuntimeValue::Number(total_beats),
                                );
                            }
                            item
                        })
                        .collect();
                    return RuntimeValue::Array(scaled_with_total);
                }
            }
            if let Expression::NumberLiteral {
                value: den,
                unit: Some(u),
                ..
            } = right
                && (u.eq_ignore_ascii_case("t") || u.eq_ignore_ascii_case("triplet"))
                && *den > 0.0
            {
                return RuntimeValue::Number((l_val.as_f64() / *den) * (2.0 / 3.0));
            }
            let l_info = unwrap_slash_chord_ident(left);
            let r_info = unwrap_slash_chord_ident(right);
            if let (Some(l_name), Some(r_name)) = (l_info, r_info)
                && r_name
                    .chars()
                    .next()
                    .is_some_and(|c| ('A'..='G').contains(&c))
                && parse_note(r_name).is_some()
                && (crate::theory::is_chord_symbol(l_name)
                    || (l_name
                        .chars()
                        .next()
                        .is_some_and(|c| ('A'..='G').contains(&c))
                        && parse_note(l_name).is_some()))
            {
                let chord_val = RuntimeValue::Str(alloc::format!("{l_name}/{r_name}"));
                let mut merged_params = HashMap::new();
                collect_param_lock_params(&l_val, &mut merged_params);
                collect_param_lock_params(&r_val, &mut merged_params);
                if merged_params.is_empty() {
                    return chord_val;
                }
                return RuntimeValue::ParamLocked {
                    base: alloc::boxed::Box::new(chord_val),
                    params: merged_params,
                };
            }
        }
        if let Some(cmp) = self.eval_comparison_op(operator, &l_val, &r_val) {
            return cmp;
        }
        let l = l_val.as_f64();
        let r = r_val.as_f64();
        let res = match operator {
            "+" => l + r,
            "-" => l - r,
            "*" => l * r,
            "/" => {
                if r == 0.0 {
                    self.diagnostics.push(crate::types::Diagnostic::new(
                        alloc::format!("Division by zero: {l} / {r}. Returning 0."),
                        1,
                        1,
                        crate::types::constants::SEVERITY_WARNING,
                    ));
                    0.0
                } else {
                    l / r
                }
            }
            "%" => {
                if r == 0.0 {
                    self.diagnostics.push(crate::types::Diagnostic::new(
                        alloc::format!("Modulus by zero: {l} % {r}. Returning 0."),
                        1,
                        1,
                        crate::types::constants::SEVERITY_WARNING,
                    ));
                    0.0
                } else {
                    l % r
                }
            }
            _ => 0.0,
        };
        RuntimeValue::Number(res)
    }

    /// Evaluates comparison and routing operators (>=, <=, ==, !=, <, >).
    pub(crate) fn eval_comparison_op(
        &mut self,
        operator: &str,
        l_val: &RuntimeValue,
        r_val: &RuntimeValue,
    ) -> Option<RuntimeValue> {
        match operator {
            ">=" => Some(RuntimeValue::Bool(l_val.as_f64() >= r_val.as_f64())),
            "<=" => Some(RuntimeValue::Bool(l_val.as_f64() <= r_val.as_f64())),
            "==" => Some(RuntimeValue::Bool(values::values_are_equal(l_val, r_val))),
            "!=" => Some(RuntimeValue::Bool(!values_are_equal(l_val, r_val))),
            "<" => Some(RuntimeValue::Bool(l_val.as_f64() < r_val.as_f64())),
            ">" => {
                if let (RuntimeValue::NodeRef(src), RuntimeValue::NodeRef(dst)) = (l_val, r_val) {
                    self.connect_audio_nodes(src, dst);
                    let bound = if crate::types::constants::is_terminal_node(dst) {
                        src.clone()
                    } else {
                        dst.clone()
                    };
                    return Some(RuntimeValue::NodeRef(bound));
                }
                if let (
                    RuntimeValue::NodeRef(src),
                    RuntimeValue::ParamTarget {
                        node_id: dst,
                        param_name,
                    },
                ) = (l_val, r_val)
                {
                    self.connections.push(crate::types::AudioConnection {
                        source_id: src.clone(),
                        source_port: None,
                        target_id: dst.clone(),
                        is_modulation: true,
                        target_param: Some(param_name.clone()),
                        mod_amount: None,
                        mod_offset: None,
                        mod_via: None,
                    });
                    return Some(RuntimeValue::NodeRef(dst.clone()));
                }
                Some(RuntimeValue::Bool(l_val.as_f64() > r_val.as_f64()))
            }
            _ => None,
        }
    }

    /// Dispatch built-in function calls to per-function handlers.
    pub fn eval_function_call(
        &mut self,
        callee: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> RuntimeValue {
        let callee_lower = callee.to_ascii_lowercase();

        // Check user-defined functions first (SynthDef, Lambda, Function)
        if let Some(result) =
            self.try_eval_user_defined(callee, &callee_lower, args, named_args, env)
        {
            return result;
        }

        if matches!(callee, "true" | "false")
            || env.get(callee).is_some_and(|bound_val| {
                matches!(
                    bound_val,
                    RuntimeValue::Number(_)
                        | RuntimeValue::Str(_)
                        | RuntimeValue::Bool(_)
                        | RuntimeValue::Array(_)
                        | RuntimeValue::Object(_)
                )
            })
        {
            let loc = self.current_call_loc.clone();
            self.emit_strict_diag(
                alloc::format!("Cannot invoke non-callable value '{callee}' as a function."),
                loc.line,
                loc.column,
                crate::types::constants::SEVERITY_ERROR,
                None,
                None,
            );
            return RuntimeValue::Number(0.0);
        }

        match callee_lower.as_str() {
            "assert" => self.eval_builtin_assert(args, named_args, env),
            "assert_eq" => self.eval_builtin_assert_eq(args, named_args, env),
            "assert_ne" => self.eval_builtin_assert_ne(args, named_args, env),
            "assert_audio" => self.eval_builtin_assert_audio(args, named_args, env),
            "progression" => self.eval_builtin_progression(args, named_args, env),
            "adsr" => self.eval_builtin_adsr_fn(args, named_args, env),
            _ if callee_lower.eq_ignore_ascii_case(MODULE_LFO) => {
                self.eval_builtin_lfo_fn(args, named_args, env)
            }
            "euclid" => self.eval_builtin_euclid_fn(args, named_args, env),
            "choose" | "pick" => self.eval_builtin_choose(args, env),
            // Only the lowercase function: `Random(...)` is the `Random` module constructor.
            "rand" | "random" if callee == callee_lower => self.eval_builtin_rand(args, env),
            CALLEE_TEMPO_RAMP | CALLEE_BPM_RAMP | "accelerando" | "ritardando" => {
                self.eval_builtin_tempo_ramp(args, named_args, env)
            }
            "audio" => self.eval_builtin_audio(args, named_args, env),
            "sample" | "multisample" | "soundfont" | "sfz" | "rompler" => {
                self.eval_builtin_multisample(&callee_lower, args, named_args, env)
            }
            CALLEE_SHUFFLE | CALLEE_SCRAMBLE => self.eval_builtin_shuffle(args, env),
            "prob" | "chance" | CALLEE_MAYBE | CALLEE_CHANCE_BLOCK => {
                self.eval_builtin_prob(args, named_args, env)
            }
            CALLEE_RANDOM_NOTES | CALLEE_RAND_NOTES => {
                self.eval_builtin_random_notes(args, named_args, env)
            }
            METHOD_DRUNK => self.eval_builtin_drunk(args, named_args, env),
            CALLEE_RANDOM_RHYTHM | CALLEE_RAND_RHYTHM => self.eval_builtin_random_rhythm(args, env),
            CALLEE_DOUBLE_TIME | CALLEE_FAST => {
                self.eval_builtin_double_time(&callee_lower, args, env)
            }
            CALLEE_HALF_TIME | CALLEE_SLOW => self.eval_builtin_half_time(&callee_lower, args, env),
            CALLEE_SPEED => self.eval_builtin_speed(args, env),
            CALLEE_EVERY_NTH | CALLEE_EVERY_N => self.eval_builtin_every_nth(args, named_args, env),
            "stack" => self.eval_builtin_stack(args, env),
            "voice" | "tts" | "ferris_voice" | "vocal" => {
                self.eval_builtin_voice(args, named_args, env)
            }
            "resample" | "async_resample" => self.eval_builtin_resample(args, named_args, env),
            KW_EVERY => self.eval_builtin_every(args, named_args, env),
            CALLEE_AT | CALLEE_SECTION | "sec" | "sect" | "part" | "scene" | "block" | "intro"
            | "verse" | "drop" | "bridge" | "break" | "breakdown" | "build" | "outro"
            | "pre_chorus" | "hook" | "coda" | "last" | "pickup" => {
                self.eval_builtin_section(callee, &callee_lower, args, named_args, env)
            }
            "jump" | "seek" => self.eval_builtin_jump(args, named_args, env),
            CALLEE_KIT | CALLEE_USE | "load_kit" => self.eval_builtin_kit(args, named_args, env),
            CALLEE_TRANSITION | "trans" | "auto_transition" => {
                self.eval_builtin_transition(args, named_args, env)
            }
            CALLEE_AUTOMATE | METHOD_RAMP | METHOD_SWEEP => {
                // NOTE: D1 deprecation of the `automate`/`ramp`/`sweep` function form is deferred to
                // gen3, to land with the ramp-by-default value-change model it points users toward
                // (SPEC §0.4). See handoff.md "D1/D2 deprecation — DEFERRED".
                self.eval_builtin_automate(args, named_args, env)
            }
            _ => self.eval_builtin_fallback(callee, &callee_lower, args, named_args, env),
        }
    }

    #[must_use]
    pub(crate) fn is_env_callable_ctor(name: &str, lower: &str, env: &Environment) -> bool {
        let is_callable_val = |v: &RuntimeValue| {
            matches!(
                v,
                RuntimeValue::Function { .. }
                    | RuntimeValue::Lambda { .. }
                    | RuntimeValue::SynthDefinition { .. }
                    | RuntimeValue::Macro { .. }
                    | RuntimeValue::NodeRef(_)
                    | RuntimeValue::Module(_)
            )
        };
        Self::resolve_dotted_module_member(name, env).is_some_and(is_callable_val)
            || env.get(&alloc::format!("__fn_param__{name}")).is_some()
            || env.get(name).is_some_and(is_callable_val)
            || env.get(lower).is_some_and(is_callable_val)
            || env.peek_case_insensitive(name).is_some_and(is_callable_val)
    }

    pub(crate) fn emit_unknown_or_noncallable_ctor_diag(
        &mut self,
        callee: &str,
        cloc: &crate::types::SourceLocation,
        fallback_loc: &crate::types::SourceLocation,
        env: &Environment,
    ) {
        let l = if cloc.line > 0 {
            cloc.line
        } else {
            fallback_loc.line
        };
        let c = if cloc.column > 0 {
            cloc.column
        } else {
            fallback_loc.column
        };
        let sev = crate::types::constants::SEVERITY_ERROR;
        if env.get(callee).is_some() {
            if !self
                .diagnostics
                .iter()
                .any(|d| d.severity == sev && d.line == l.max(1))
            {
                self.emit_strict_diag(
                    alloc::format!("Cannot invoke non-callable value '{callee}' as a function."),
                    l,
                    c,
                    sev,
                    None,
                    None,
                );
            }
        } else {
            let sug = crate::audio_engine_bridge::closest_module_name(callee);
            self.emit_strict_diag(
                crate::audio_engine_bridge::unknown_module_message(callee, sug.as_deref()),
                l,
                c,
                sev,
                sug,
                None,
            );
        }
    }

    pub(crate) fn collect_diag_array_literals_in_stmts(
        stmts: &[crate::types::Statement],
        diag_env: &mut Environment,
    ) {
        const DIAG_ARRAY_AST_PREFIX: &str = "__diag_array_ast__";
        for stmt in stmts {
            match stmt {
                crate::types::Statement::Assignment {
                    target: Expression::Identifier { name, .. },
                    value: expr @ Expression::ArrayLiteral { .. },
                    ..
                } => {
                    diag_env.set(
                        alloc::format!("{DIAG_ARRAY_AST_PREFIX}{name}"),
                        RuntimeValue::Macro {
                            body: alloc::boxed::Box::new(crate::types::MacroBody::Transform(
                                expr.clone(),
                            )),
                        },
                    );
                }
                crate::types::Statement::Declaration {
                    name,
                    init: Some(expr @ Expression::ArrayLiteral { .. }),
                    ..
                } => {
                    diag_env.set(
                        alloc::format!("{DIAG_ARRAY_AST_PREFIX}{name}"),
                        RuntimeValue::Macro {
                            body: alloc::boxed::Box::new(crate::types::MacroBody::Transform(
                                expr.clone(),
                            )),
                        },
                    );
                }
                crate::types::Statement::ExpressionStatement {
                    expression: Expression::FunctionCall { args, .. },
                    ..
                } => {
                    for arg in args {
                        if let Expression::Block { statements, .. } = arg {
                            Self::collect_diag_array_literals_in_stmts(statements, diag_env);
                        }
                    }
                }
                crate::types::Statement::LoopStatement { body, .. }
                | crate::types::Statement::TestBlock { body, .. }
                | crate::types::Statement::FunctionDef { body, .. }
                | crate::types::Statement::SynthDef { body, .. }
                | crate::types::Statement::ModuleDef { body, .. } => {
                    Self::collect_diag_array_literals_in_stmts(body, diag_env);
                }
                _ => {}
            }
        }
    }

    #[must_use]
    fn runtime_val_to_diag_expr(
        val: &RuntimeValue,
        loc: &crate::types::SourceLocation,
    ) -> Expression {
        match val {
            RuntimeValue::Number(n) => Expression::NumberLiteral {
                value: *n,
                unit: None,
                loc: loc.clone(),
            },
            RuntimeValue::Bool(b) => Expression::Identifier {
                name: (if *b { "true" } else { "false" }).into(),
                loc: loc.clone(),
            },
            RuntimeValue::Str(s) | RuntimeValue::NodeRef(s) => {
                if let Some(tag) = s.strip_prefix('#') {
                    Expression::SymbolTag {
                        tag: tag.to_string(),
                        loc: loc.clone(),
                    }
                } else if let Some(info) = crate::theory::parse_note(s) {
                    Expression::NoteLiteral {
                        note: s.clone(),
                        midi: info.midi,
                        freq: info.freq,
                        loc: loc.clone(),
                    }
                } else {
                    Expression::Identifier {
                        name: s.clone().into(),
                        loc: loc.clone(),
                    }
                }
            }
            _ => Expression::NumberLiteral {
                value: val.as_f64(),
                unit: None,
                loc: loc.clone(),
            },
        }
    }

    #[must_use]
    fn resolve_array_expr_elements(
        expr: &Expression,
        env: Option<&Environment>,
    ) -> Option<Vec<Expression>> {
        const DIAG_ARRAY_AST_PREFIX: &str = "__diag_array_ast__";
        match expr {
            Expression::ArrayLiteral { elements, .. } => Some(elements.clone()),
            Expression::Identifier { name, loc } => {
                let scope = env?;
                let ast_key = alloc::format!("{DIAG_ARRAY_AST_PREFIX}{name}");
                if let Some(RuntimeValue::Macro { body }) = scope.get(&ast_key)
                    && let crate::types::MacroBody::Transform(Expression::ArrayLiteral {
                        elements,
                        ..
                    }) = body.as_ref()
                {
                    return Some(elements.clone());
                }
                if let Some(RuntimeValue::Array(items)) = scope.get(name.as_str()) {
                    return Some(
                        items
                            .iter()
                            .map(|item| Self::runtime_val_to_diag_expr(item, loc))
                            .collect(),
                    );
                }
                None
            }
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn resolve_choose_candidate_exprs(
        choices: &[Expression],
        weights: Option<&[Expression]>,
        env: Option<&Environment>,
    ) -> Vec<Expression> {
        if choices.len() == 1
            && matches!(choices[0], Expression::Identifier { .. })
            && let Some(elems) = Self::resolve_array_expr_elements(&choices[0], env)
        {
            return elems;
        }
        if choices.len() == 2
            && weights.is_none()
            && let Some(pool_elems) = Self::resolve_array_expr_elements(&choices[0], env)
            && let Some(weight_elems) = Self::resolve_array_expr_elements(&choices[1], env)
            && !weight_elems.is_empty()
            && weight_elems.iter().all(|w| {
                matches!(
                    w,
                    Expression::NumberLiteral { .. } | Expression::UnaryExpression { .. }
                )
            })
        {
            return pool_elems;
        }
        choices.to_vec()
    }

    pub(crate) fn try_validate_stochastic_param_bounds_in_env(
        &mut self,
        callee: &str,
        canonical: &str,
        pn: &str,
        pe: &Expression,
        _enforce_range: bool,
        env: Option<&Environment>,
    ) -> bool {
        match pe {
            Expression::Choose {
                choices, weights, ..
            } => {
                let candidates =
                    Self::resolve_choose_candidate_exprs(choices, weights.as_deref(), env);
                for choice in &candidates {
                    self.validate_single_param_unit_and_range_opts_in_env(
                        callee, canonical, pn, choice, true, env,
                    );
                }
                true
            }
            Expression::Rand { min, max, .. } => {
                self.validate_single_param_unit_and_range_opts_in_env(
                    callee, canonical, pn, min, true, env,
                );
                self.validate_single_param_unit_and_range_opts_in_env(
                    callee, canonical, pn, max, true, env,
                );
                true
            }
            _ => false,
        }
    }

    pub(crate) fn validate_single_param_unit_and_range(
        &mut self,
        callee: &str,
        canonical: &str,
        pn: &str,
        pe: &Expression,
    ) {
        self.validate_single_param_unit_and_range_opts_in_env(
            callee, canonical, pn, pe, false, None,
        );
    }

    pub(crate) fn validate_single_param_unit_and_range_in_env(
        &mut self,
        callee: &str,
        canonical: &str,
        pn: &str,
        pe: &Expression,
        env: &Environment,
    ) {
        self.validate_single_param_unit_and_range_opts_in_env(
            callee,
            canonical,
            pn,
            pe,
            false,
            Some(env),
        );
    }

    pub(crate) fn validate_single_param_unit_and_range_opts(
        &mut self,
        callee: &str,
        canonical: &str,
        pn: &str,
        pe: &Expression,
        enforce_range: bool,
    ) {
        self.validate_single_param_unit_and_range_opts_in_env(
            callee,
            canonical,
            pn,
            pe,
            enforce_range,
            None,
        );
    }
}

#[must_use]
fn unwrap_slash_chord_ident(expr: &Expression) -> Option<&str> {
    match expr {
        Expression::Identifier { name, .. } => Some(name.as_str()),
        Expression::NoteLiteral { note, .. } => Some(note.as_str()),
        Expression::RomanNumeral { numeral, .. } => Some(numeral.as_str()),
        Expression::ParamLock { target, .. } => unwrap_slash_chord_ident(target),
        _ => None,
    }
}

fn collect_param_lock_params(val: &RuntimeValue, out: &mut HashMap<String, RuntimeValue>) {
    if let RuntimeValue::ParamLocked { base, params } = val {
        collect_param_lock_params(base, out);
        for (k, v) in params {
            out.insert(k.clone(), v.clone());
        }
    }
}
