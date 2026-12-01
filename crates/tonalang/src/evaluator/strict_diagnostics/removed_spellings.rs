//! Appendix B removed-spelling AST validation (`DiagnosticCode::RemovedSpelling`, `SEVERITY_ERROR`).

use hashbrown::HashMap;

use super::{Environment, Evaluator, Expression, SourceLocation, Statement};

impl Evaluator {
    pub(crate) fn check_removed_ctor_name(
        &mut self,
        callee: &str,
        cloc: &SourceLocation,
        fallback_loc: &SourceLocation,
    ) -> bool {
        let trimmed = callee.trim();
        let lower = trimmed.to_ascii_lowercase();
        let replacement = crate::evaluator::constants::REMOVED_CTOR_SPELLINGS
            .iter()
            .find(|&&(removed, _)| removed == trimmed)
            .map(|&(_, canon)| canon)
            .or(match lower.as_str() {
                "euclid" => Some("track [x(k, n)]"),
                "pickup" => Some("last(1bar) { ... }"),
                "transition" | "trans" => Some("transition: #riser"),
                "cue" => Some("live { }"),
                "drums" | "drumkit" => Some("kit: #punchy_dance"),
                "automate" => Some("song { } automation lanes"),
                "tempo_ramp" | "bpm_ramp" => Some("song { bpm 1: 120 5: 140 }"),
                "gain_db" => Some(".gain(-3db) or mix { }"),
                "soundfont" | "sfz" | "rompler" | "multisample" => Some("Sample(\"path\")"),
                _ => None,
            });
        let Some(canon) = replacement else {
            return false;
        };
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
        self.emit_removed_spelling_diag(
            format!(
                "RemovedSpelling: '{callee}' is removed per SPEC.md Appendix B; use '{canon}' instead."
            ),
            l,
            c,
            canon.to_string(),
            format!("use '{canon}'"),
        );
        true
    }

    #[must_use]
    fn callee_allows_hold_param(callee: &str, env: &Environment) -> bool {
        const MAX_HOLD_DEF_DEPTH: usize = 8;
        if callee.trim().is_empty() {
            return false;
        }
        let mut cur: alloc::borrow::Cow<'_, str> = alloc::borrow::Cow::Borrowed(callee);
        let mut cur_env = env;
        for depth in 0..MAX_HOLD_DEF_DEPTH {
            let resolved = if depth == 0 {
                Self::resolve_synth_def_with_env(&cur, cur_env)
            } else {
                Self::resolve_synth_def_with_env(&cur, cur_env)
                    .or_else(|| Self::resolve_synth_def_in_modules_with_env(&cur, env))
            };
            let Some(((params, body), def_lex_env)) = resolved else {
                break;
            };
            if params
                .iter()
                .any(|(formal, _)| formal.eq_ignore_ascii_case("hold"))
            {
                return true;
            }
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
                    && !inner.eq_ignore_ascii_case(&cur)
                {
                    next_callee = Some(inner);
                    break;
                }
            }
            let Some(inner) = next_callee else {
                break;
            };
            cur = inner;
        }
        let canonical = Self::resolve_canonical_module_in_env(callee, env);
        let reg = crate::audio_engine_bridge::module_registry();
        reg.is_registered(&canonical)
            && reg
                .get_valid_parameters(&canonical)
                .iter()
                .any(|p| p.eq_ignore_ascii_case("hold"))
    }

    pub(crate) fn check_removed_named_arg_keys_filtered(
        &mut self,
        n_args: &HashMap<String, Expression>,
        allow_seq_vol: bool,
        allow_module_hold: bool,
    ) {
        for (pn, pe) in n_args {
            if allow_seq_vol && pn.eq_ignore_ascii_case("vol") {
                continue;
            }
            if allow_module_hold && pn.eq_ignore_ascii_case("hold") {
                continue;
            }
            let pl = pe.location();
            if pn.eq_ignore_ascii_case("hold") {
                self.emit_removed_spelling_diag(
                    "RemovedSpelling: 'hold:' duration modifier is removed per SPEC.md Appendix B; use ':dur' step suffix or 'pat * n' instead.".to_string(),
                    pl.line,
                    pl.column,
                    ":2".to_string(),
                    "use ':dur' step suffix or 'pat * n'".to_string(),
                );
                continue;
            }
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
            }
        }
    }

    fn check_removed_play_seq_kwargs(
        &mut self,
        object: &Expression,
        n_args: &HashMap<String, Expression>,
    ) {
        let track_lbl = match object {
            Expression::Identifier { name, .. } => name.as_str(),
            _ => "track",
        };
        for (pn, pe) in n_args {
            let pl = pe.location();
            let lower = pn.to_ascii_lowercase();
            let sug_opt = match lower.as_str() {
                "step" => Some(String::from("[...]/8")),
                "dur" | "bars" => Some(String::from(":dur or pat * n")),
                "repeat" | "rep" | "repeats" | "times" => Some(String::from("pat * 2")),
                "vels" | "velocities" => Some(String::from(".vel([...])")),
                "gate" | "gates" => Some(String::from(".gate(...)")),
                "cutoffs" | "cutoff" => Some(format!("{track_lbl}.cutoff [...]")),
                _ => None,
            };
            if let Some(sug) = sug_opt {
                self.emit_removed_spelling_diag(
                    format!(
                        "RemovedSpelling: '{pn}:' sequencing keyword argument on pattern playback is removed per SPEC.md Appendix B; use '{sug}' instead."
                    ),
                    pl.line,
                    pl.column,
                    sug.clone(),
                    format!("use '{sug}'"),
                );
            }
        }
    }

    fn check_removed_special_method_forms(
        &mut self,
        object: &Expression,
        method: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        loc: &SourceLocation,
        env: &Environment,
    ) {
        let m_low = method.to_ascii_lowercase();
        if let Expression::SymbolTag { tag, .. } = object
            && matches!(m_low.as_str(), "fast" | "slow")
        {
            let clean = tag.trim_start_matches(['#', ':']);
            self.emit_removed_spelling_diag(
                format!(
                    "RemovedSpelling: '#{clean}.{method}(...)' is removed per SPEC.md Appendix B; use 'speed:' instead."
                ),
                loc.line,
                loc.column,
                "speed:".to_string(),
                "use 'speed:'".to_string(),
            );
            return;
        }
        if m_low == "slice" {
            let is_array_receiver = matches!(object, Expression::ArrayLiteral { .. })
                || matches!(
                    object,
                    Expression::Identifier { name, .. }
                        if matches!(env.get(name.as_str()), Some(super::RuntimeValue::Array(_)))
                );
            if is_array_receiver || args.len() >= 2 {
                self.emit_removed_spelling_diag(
                    "RemovedSpelling: '.slice(a, b)' on patterns/arrays is removed per SPEC.md Appendix B; use range indexing 'p[a..b]' instead.".to_string(),
                    loc.line,
                    loc.column,
                    "p[0..2]".to_string(),
                    "use 'p[a..b]'".to_string(),
                );
            }
        } else if (m_low == "vel" || m_low == "velocity")
            && let Some(Expression::UnaryExpression { operator, .. }) = args.first()
            && (operator == "+" || operator == "-")
        {
            self.emit_removed_spelling_diag(
                format!(
                    "RemovedSpelling: '.{method}({operator}...)' relative offset is removed per SPEC.md Appendix B; use multiplicative scale '.vel(0.8)' or ramp '.vel(0.4 -> 1.0)' instead."
                ),
                loc.line,
                loc.column,
                ".vel(0.8)".to_string(),
                "use '.vel(scale)' or '.vel(a -> b)'".to_string(),
            );
        } else if m_low == "filter" {
            let first_is_lambda = matches!(args.first(), Some(Expression::Lambda { .. }))
                || matches!(
                    args.first(),
                    Some(Expression::Identifier { name, .. })
                        if matches!(
                            env.get(name.as_str()),
                            Some(
                                super::RuntimeValue::Lambda { .. }
                                    | super::RuntimeValue::Function { .. }
                            )
                        )
                );
            let is_array_receiver = matches!(object, Expression::ArrayLiteral { .. })
                || matches!(
                    object,
                    Expression::Identifier { name, .. }
                        if matches!(env.get(name.as_str()), Some(super::RuntimeValue::Array(_)))
                );
            if named_args.is_some() || (!first_is_lambda && !is_array_receiver) {
                self.emit_removed_spelling_diag(
                    "RemovedSpelling: '.filter(...)' device method is removed per SPEC.md Appendix B; use '.lpf(...)', '.hpf(...)', '.bpf(...)', or '.notch(...)' with 'type:' instead.".to_string(),
                    loc.line,
                    loc.column,
                    ".lpf(800hz, type: #svf)".to_string(),
                    "use '.lpf(..., type:)' / '.hpf(...)' / '.bpf(...)'".to_string(),
                );
            }
        } else if m_low == "pitch_lock"
            && let Some(n_args) = named_args
        {
            for (pn, pe) in n_args {
                let pl = pe.location();
                let rep_opt = match pn.to_ascii_lowercase().as_str() {
                    "key" => Some("root"),
                    "formant_shift" => Some("formant"),
                    "pitch_shift" => Some("transpose"),
                    _ => None,
                };
                if let Some(rep) = rep_opt {
                    self.emit_removed_spelling_diag(
                        format!(
                            "RemovedSpelling: '{pn}:' on '.pitch_lock(...)' is removed per SPEC.md Appendix B; use '{rep}:' instead."
                        ),
                        pl.line,
                        pl.column,
                        rep.to_string(),
                        format!("use '{rep}:'"),
                    );
                }
            }
        }
    }

    pub(crate) fn check_removed_voice_positional_lyrics(
        &mut self,
        callee: &str,
        args: &[Expression],
    ) {
        if (callee == "Voice" || callee == "voice")
            && let Some(Expression::StringLiteral { loc, .. }) = args.first()
        {
            self.emit_removed_spelling_diag(
                "RemovedSpelling: positional lyric string in 'Voice(\"...\")' is removed per SPEC.md §14.4 & Appendix B; place the lyric string on the line directly under the Voice track's pattern.".to_string(),
                loc.line,
                loc.column,
                "lyric line under pattern".to_string(),
                "place the lyric line under the pattern".to_string(),
            );
        }
    }

    fn check_removed_video_out_kwargs(
        &mut self,
        callee: &str,
        n_args: &HashMap<String, Expression>,
    ) {
        let canonical = crate::audio_engine_bridge::resolve_canonical_module(callee);
        if canonical != audio_engine::modules::names::MODULE_VIDEO_OUT
            && !callee.eq_ignore_ascii_case("VideoOut")
        {
            return;
        }
        for (pn, pe) in n_args {
            let pl = pe.location();
            let rep_opt = match pn.to_ascii_lowercase().as_str() {
                "preset" => Some("scene:"),
                "palette" => Some("theme:"),
                _ => None,
            };
            if let Some(rep) = rep_opt {
                self.emit_removed_spelling_diag(
                    format!(
                        "RemovedSpelling: '{pn}:' on 'VideoOut' is removed per SPEC.md §15 & Appendix B; use '{rep}' instead."
                    ),
                    pl.line,
                    pl.column,
                    rep.to_string(),
                    format!("use '{rep}'"),
                );
            }
        }
    }

    pub(crate) fn check_inline_device_pipe_expr(&mut self, expr: &Expression) {
        if let Expression::BinaryExpression {
            left,
            operator,
            right,
            loc,
        } = expr
        {
            self.check_inline_device_pipe_expr(left);
            self.check_inline_device_pipe_expr(right);
            if operator == ">" {
                if matches!(left.as_ref(), Expression::ArrayLiteral { .. }) {
                    self.emit_removed_spelling_diag(
                        "RemovedSpelling: '[a b] > Bus()' array pipe is removed per SPEC.md Appendix B; use 'Bus(a, b)' instead.".to_string(),
                        loc.line,
                        loc.column,
                        "Bus(a, b)".to_string(),
                        "use 'Bus(a, b)'".to_string(),
                    );
                } else if matches!(right.as_ref(), Expression::FunctionCall { .. }) {
                    self.emit_removed_spelling_diag(
                        "RemovedSpelling: '>' inline device-chain pipe is removed per SPEC.md Appendix B; use method chains (e.g. '.reverb(0.3)') instead.".to_string(),
                        loc.line,
                        loc.column,
                        "method chains".to_string(),
                        "use method chains (e.g. '.reverb(0.3)')".to_string(),
                    );
                }
            }
        }
    }

    pub(crate) fn check_pipe_statement_removed_forms(
        &mut self,
        source: &Expression,
        operator: &str,
        destination: &Expression,
        chain: &[crate::types::PipeHop],
        loc: &SourceLocation,
    ) {
        let is_stem_dest = |d: &Expression| match d {
            Expression::MethodCall { method, .. } => method.eq_ignore_ascii_case("stem"),
            Expression::MemberAccess { property, .. } => property.eq_ignore_ascii_case("stem"),
            _ => false,
        };
        if operator == ">>"
            || chain.iter().any(|h| h.operator == ">>")
            || is_stem_dest(destination)
            || chain.iter().any(|h| is_stem_dest(&h.destination))
        {
            let src_lbl = match source {
                Expression::Identifier { name, .. } => name.as_str(),
                _ => "kick",
            };
            let sug = format!("{src_lbl}.env");
            self.emit_removed_spelling_diag(
                format!(
                    "RemovedSpelling: '>>' / '.stem(...)' visual stem routing is removed per SPEC.md §15 & Appendix B; read track features like '{sug}' inside shader functions instead."
                ),
                loc.line,
                loc.column,
                sug.clone(),
                format!("use '{sug}'"),
            );
            return;
        }
        if operator == ">" {
            if matches!(source, Expression::ArrayLiteral { .. }) {
                self.emit_removed_spelling_diag(
                    "RemovedSpelling: '[a b] > Bus()' array pipe is removed per SPEC.md Appendix B; use 'Bus(a, b)' instead.".to_string(),
                    loc.line,
                    loc.column,
                    "Bus(a, b)".to_string(),
                    "use 'Bus(a, b)'".to_string(),
                );
                return;
            }
            if matches!(destination, Expression::FunctionCall { .. })
                || chain.iter().any(|h| {
                    h.operator == ">" && matches!(h.destination, Expression::FunctionCall { .. })
                })
            {
                self.emit_removed_spelling_diag(
                    "RemovedSpelling: '>' inline device-chain pipe is removed per SPEC.md Appendix B; use method chains instead.".to_string(),
                    loc.line,
                    loc.column,
                    "method chains".to_string(),
                    "use method chains".to_string(),
                );
            }
        }
    }

    pub(crate) fn check_removed_patterns_and_exprs(
        &mut self,
        expr: &Expression,
        env: &Environment,
    ) {
        self.check_inline_device_pipe_expr(expr);
        match expr {
            Expression::StringLiteral { value, loc } if value == "." || value.starts_with(".:") => {
                self.emit_removed_spelling_diag(
                    "RemovedSpelling: '.' rest is removed per SPEC.md Appendix B; use '_' for rests instead.".into(),
                    loc.line,
                    loc.column,
                    "_".into(),
                    "use '_' for rests".into(),
                );
            }
            Expression::Identifier { name, loc } if name.as_str() == "." => {
                self.emit_removed_spelling_diag(
                    "RemovedSpelling: '.' rest is removed per SPEC.md Appendix B; use '_' for rests instead.".into(),
                    loc.line,
                    loc.column,
                    "_".into(),
                    "use '_' for rests".into(),
                );
            }
            Expression::ArrayLiteral { elements, .. } => {
                for el in elements {
                    if let Expression::ArrayLiteral {
                        elements: sub,
                        loc: sub_loc,
                    } = el
                        && sub.len() == 2
                        && matches!(
                            (&sub[0], &sub[1]),
                            (
                                Expression::NoteLiteral { .. } | Expression::RomanNumeral { .. },
                                Expression::NumberLiteral { unit: None, .. }
                            )
                        )
                    {
                        self.emit_removed_spelling_diag(
                            "RemovedSpelling: '[note, velocity]' tuple is removed per SPEC.md Appendix B; write 'C3@0.8' instead.".to_string(),
                            sub_loc.line,
                            sub_loc.column,
                            "C3@0.8".to_string(),
                            "use '@velocity' suffix (e.g. 'C3@0.8')".to_string(),
                        );
                    }
                    self.check_removed_patterns_and_exprs(el, env);
                }
            }
            Expression::ParamLock { target, params, .. } => {
                self.check_removed_patterns_and_exprs(target, env);
                self.validate_step_lock_params(params, env);
                for v in params.values() {
                    self.check_removed_patterns_and_exprs(v, env);
                }
            }
            Expression::FunctionCall {
                callee,
                args,
                named_args,
                loc,
            } => {
                self.check_removed_ctor_name(callee, loc, loc);
                self.check_removed_voice_positional_lyrics(callee, args);
                self.validate_positional_and_named_tags(callee, args, named_args.as_ref(), loc);
                if let Some(n) = named_args {
                    self.check_removed_video_out_kwargs(callee, n);
                    let allow_hold = Self::callee_allows_hold_param(callee, env);
                    self.check_removed_named_arg_keys_filtered(n, false, allow_hold);
                    for a in n.values() {
                        self.check_removed_patterns_and_exprs(a, env);
                    }
                }
                for a in args {
                    self.check_removed_patterns_and_exprs(a, env);
                }
            }
            Expression::MethodCall {
                object,
                method,
                args,
                named_args,
                loc,
            } => {
                self.check_removed_method_call(object, method, args, named_args.as_ref(), loc, env);
            }
            Expression::Block { statements, .. } => {
                for s in statements {
                    self.check_removed_in_stmt(s, env, false, true);
                }
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                loc,
            } => {
                if operator == "%"
                    && (matches!(left.as_ref(), Expression::ArrayLiteral { .. })
                        || matches!(
                            left.as_ref(),
                            Expression::Identifier { name, .. }
                                if matches!(env.get(name.as_str()), Some(super::RuntimeValue::Array(_)))
                        ))
                {
                    self.emit_removed_spelling_diag(
                        "RemovedSpelling: '%N' polymeter suffix on patterns is removed per SPEC.md Appendix B; use sub-group ':length' or inline Euclidean 'x(k, n)' instead.".to_string(),
                        loc.line,
                        loc.column,
                        ":length".to_string(),
                        "use sub-group ':length' or 'x(k, n)'".to_string(),
                    );
                }
                self.check_removed_patterns_and_exprs(left, env);
                self.check_removed_patterns_and_exprs(right, env);
            }
            Expression::UnaryExpression { argument, .. }
            | Expression::Probabilistic { expr: argument, .. } => {
                self.check_removed_patterns_and_exprs(argument, env);
            }
            Expression::Lambda { body, .. } => self.check_removed_patterns_and_exprs(body, env),
            Expression::Choose {
                choices, weights, ..
            } => {
                for choice in choices {
                    self.check_removed_patterns_and_exprs(choice, env);
                }
                for weight in weights.iter().flatten() {
                    self.check_removed_patterns_and_exprs(weight, env);
                }
            }
            Expression::SymbolTag { tag, loc } => {
                self.check_removed_brand_tag(tag, loc);
            }
            _ => {}
        }
    }

    pub(crate) fn check_removed_brand_tag(&mut self, tag: &str, loc: &SourceLocation) -> bool {
        let clean = tag
            .trim()
            .trim_start_matches(['#', ':'])
            .to_ascii_lowercase();
        let Some(canon) = crate::evaluator::constants::removed_brand_tag_replacement(&clean) else {
            return false;
        };
        let line = loc.line.max(1);
        let col = loc.column.max(1);
        let needle = format!("'#{clean}'");
        if self.diagnostics.iter().any(|d| {
            d.line == line
                && d.code == Some(crate::types::DiagnosticCode::RemovedSpelling)
                && d.message.contains(&needle)
        }) {
            return true;
        }
        self.emit_removed_spelling_diag(
            format!(
                "RemovedSpelling: '#{clean}' is removed per SPEC.md Appendix B; use '{canon}' instead."
            ),
            line,
            col,
            canon.to_string(),
            format!("use '{canon}'"),
        );
        true
    }

    fn validate_quantize_method_tag(&mut self, args: &[Expression], env: &Environment) {
        let Some(Expression::SymbolTag { tag, loc }) = args.first() else {
            return;
        };
        let clean = tag
            .trim()
            .trim_start_matches(['#', ':'])
            .to_ascii_lowercase();
        if clean.is_empty() {
            return;
        }
        let valid = matches!(
            clean.as_str(),
            "scale" | "chord" | "chromatic" | "aeolian" | "ionian"
        ) || crate::lens::values::SUPPORTED_SCALES.contains(&clean.as_str())
            || env
                .aliases()
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case(&clean));
        if !valid {
            self.emit_strict_diag(
                format!(
                    "Unknown quantize target '#{clean}'; expected '#scale' or a valid scale tag like '#minor'."
                ),
                loc.line,
                loc.column,
                super::SEVERITY_ERROR,
                Some("#scale".to_string()),
                None,
            );
        }
    }

    fn check_removed_method_call(
        &mut self,
        object: &Expression,
        method: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        loc: &SourceLocation,
        env: &Environment,
    ) {
        self.check_removed_patterns_and_exprs(object, env);
        let is_synthetic_juxtaposition_play =
            method.eq_ignore_ascii_case("play") && *loc == *object.location();
        if !is_synthetic_juxtaposition_play
            && let Some(&(_, template)) = crate::evaluator::constants::REMOVED_METHODS
                .iter()
                .find(|&&(m, _)| m.eq_ignore_ascii_case(method))
        {
            let line = loc.line.max(1);
            let col = loc.column.max(1);
            let needle = format!("'.{method}()'");
            let unknown_needle = format!("unknown method '.{method}()'");
            self.diagnostics.retain(|d| {
                let dup_removed = d.line == line
                    && d.column == col
                    && d.code == Some(crate::types::DiagnosticCode::RemovedSpelling)
                    && d.message.contains(&needle);
                let spurious_unknown =
                    d.line == line && d.code.is_none() && d.message.contains(&unknown_needle);
                !(dup_removed || spurious_unknown)
            });
            let concrete = if method.eq_ignore_ascii_case("seq")
                && let Expression::MemberAccess {
                    object: inner,
                    property,
                    ..
                } = object
                && let Expression::Identifier { name, .. } = inner.as_ref()
            {
                format!("{name}.{property} [...]")
            } else if let Expression::Identifier { name, .. } = object {
                template.replace("track", name)
            } else {
                template.to_string()
            };
            self.emit_removed_spelling_diag(
                format!(
                    "RemovedSpelling: '.{method}()' is removed per SPEC.md Appendix B; use '{concrete}' instead."
                ),
                line,
                col,
                concrete.clone(),
                format!("use '{concrete}'"),
            );
        }
        if method.eq_ignore_ascii_case("quantize") {
            self.validate_quantize_method_tag(args, env);
        }
        self.check_removed_special_method_forms(object, method, args, named_args, loc, env);
        self.validate_method_tag_args(method, args, named_args, loc);
        if let Some(n) = named_args {
            if method.eq_ignore_ascii_case("play") {
                self.check_removed_play_seq_kwargs(object, n);
            }
            let is_seq_or_rhythm_method = matches!(
                method.to_ascii_lowercase().as_str(),
                "play"
                    | "hit"
                    | "on"
                    | "every"
                    | "off"
                    | "four"
                    | "backbeat"
                    | "8ths"
                    | "16ths"
                    | "walk"
                    | "follow"
                    | "seq"
                    | "roll"
                    | "arp"
            );
            let allow_hold = !is_seq_or_rhythm_method
                && !method.eq_ignore_ascii_case("gate")
                && Self::callee_allows_hold_param(method, env);
            self.check_removed_named_arg_keys_filtered(n, is_seq_or_rhythm_method, allow_hold);
            for a in n.values() {
                self.check_removed_patterns_and_exprs(a, env);
            }
        }
        for a in args {
            self.check_removed_patterns_and_exprs(a, env);
        }
    }

    pub(crate) fn check_removed_in_stmt(
        &mut self,
        stmt: &Statement,
        env: &Environment,
        in_fn_body: bool,
        in_section: bool,
    ) {
        if in_fn_body {
            self.check_shader_fn_stmt_for_stem_n(stmt);
        }
        match stmt {
            Statement::GlobalSetting {
                setting,
                value,
                loc,
            } => {
                let s = setting.to_ascii_lowercase();
                if s == "arrange" || s == "arrangement" || s == "timeline" {
                    self.emit_removed_spelling_diag(
                        format!(
                            "RemovedSpelling: '{setting}' directive is removed per SPEC.md Appendix B; use 'song {{ }}' instead."
                        ),
                        loc.line,
                        loc.column,
                        "song".to_string(),
                        "use 'song { }'".to_string(),
                    );
                } else if matches!(s.as_str(), "focus" | "active" | "cue") {
                    self.emit_removed_spelling_diag(
                        format!(
                            "RemovedSpelling: '{setting}' directive is removed per SPEC.md Appendix B; use 'live {{ }}' instead."
                        ),
                        loc.line,
                        loc.column,
                        "live".to_string(),
                        "use 'live { }'".to_string(),
                    );
                }
                self.check_removed_patterns_and_exprs(value, env);
            }
            Statement::Declaration {
                module_type,
                init,
                config,
                ..
            } => {
                if let Some(e) = init {
                    self.check_removed_patterns_and_exprs(e, env);
                }
                if let Some(c) = config {
                    if let Some(mt) = module_type {
                        self.check_removed_video_out_kwargs(mt, c);
                    }
                    let allow_hold = module_type
                        .as_deref()
                        .is_some_and(|mt| Self::callee_allows_hold_param(mt, env));
                    self.check_removed_named_arg_keys_filtered(c, false, allow_hold);
                    for e in c.values() {
                        self.check_removed_patterns_and_exprs(e, env);
                    }
                }
            }
            Statement::ExpressionStatement { expression, .. } => {
                self.check_removed_patterns_and_exprs(expression, env);
            }
            Statement::Return { value: Some(e), .. } => {
                self.check_removed_patterns_and_exprs(e, env);
            }
            Statement::Assignment { target, value, loc } => {
                if let Expression::MemberAccess { property, .. } = target {
                    if matches!(property.as_str(), "text" | "lyrics" | "say") {
                        self.emit_removed_spelling_diag(
                            format!(
                                "RemovedSpelling: '.{property} = ...' is removed per SPEC.md §14.4 & Appendix B; write the lyric string on the line under the Voice pattern instead."
                            ),
                            loc.line,
                            loc.column,
                            "lyric line under pattern".to_string(),
                            "write the lyric line under the Voice pattern".to_string(),
                        );
                    } else if !in_section && !in_fn_body {
                        self.emit_removed_spelling_diag(
                            format!(
                                "RemovedSpelling: top-level '.{property} = ...' assignment outside '#section' is removed per SPEC.md Appendix B; pass '{property}:' in the declaration or set it inside a '#section' block."
                            ),
                            loc.line,
                            loc.column,
                            "argument in declaration".to_string(),
                            "pass argument in declaration or inside '#section'".to_string(),
                        );
                    }
                }
                self.check_removed_patterns_and_exprs(target, env);
                self.check_removed_patterns_and_exprs(value, env);
            }
            Statement::PipeStatement {
                source,
                operator,
                destination,
                chain,
                loc,
            } => {
                self.check_pipe_statement_removed_forms(source, operator, destination, chain, loc);
                self.check_removed_patterns_and_exprs(source, env);
                self.check_removed_patterns_and_exprs(destination, env);
                for h in chain {
                    self.check_removed_patterns_and_exprs(&h.destination, env);
                }
            }
            Statement::LoopStatement {
                duration,
                body,
                loc,
            } => {
                self.emit_removed_spelling_diag(
                    "RemovedSpelling: 'loop(...) { }' block is removed per SPEC.md Appendix B; use a '#section' block instead.".to_string(),
                    loc.line,
                    loc.column,
                    "#section 4bars { ... }".to_string(),
                    "use '#section 4bars { ... }'".to_string(),
                );
                self.check_removed_patterns_and_exprs(duration, env);
                for s in body {
                    self.check_removed_in_stmt(s, env, false, true);
                }
            }
            Statement::FunctionDef { body, .. } => {
                for s in body {
                    self.check_removed_in_stmt(s, env, true, false);
                }
            }
            Statement::SynthDef { body, .. }
            | Statement::ModuleDef { body, .. }
            | Statement::TestBlock { body, .. } => {
                for s in body {
                    self.check_removed_in_stmt(s, env, false, true);
                }
            }
            Statement::MacroDef(macro_def) => {
                self.check_removed_patterns_and_exprs(&macro_def.initial_value, env);
                for tgt in &macro_def.targets {
                    self.check_removed_patterns_and_exprs(&tgt.min, env);
                    self.check_removed_patterns_and_exprs(&tgt.max, env);
                    let leaf = tgt.path.rsplit('.').next().unwrap_or(tgt.path.as_str());
                    if let Some(rep) = Self::removed_param_replacement(leaf) {
                        let tloc = tgt.min.location();
                        self.emit_removed_spelling_diag(
                            format!(
                                "RemovedSpelling: parameter '{leaf}' in macro target '{}' is removed per SPEC.md Appendix B; use '{rep}' instead.",
                                tgt.path
                            ),
                            tloc.line,
                            tloc.column,
                            rep.to_string(),
                            format!("use '{rep}'"),
                        );
                    }
                }
            }
            Statement::PresetDef { body, loc, .. } => {
                self.check_removed_in_preset_def(body, loc, env);
            }
            Statement::Song(song) => {
                for row in &song.rows {
                    self.check_removed_in_song_row(row);
                }
            }
            _ => {}
        }
    }

    fn check_removed_in_preset_def(
        &mut self,
        body: &crate::types::PresetBody,
        loc: &SourceLocation,
        env: &Environment,
    ) {
        match body {
            crate::types::PresetBody::Instrument(expr) => {
                self.check_removed_patterns_and_exprs(expr, env);
            }
            crate::types::PresetBody::Fragment(steps) => {
                let dummy_receiver = Expression::Identifier {
                    name: crate::types::CompactIdent::from("__preset_fx_chain"),
                    loc: loc.clone(),
                };
                for step in steps {
                    if let Some(&(_, template)) = crate::evaluator::constants::REMOVED_METHODS
                        .iter()
                        .find(|&&(m, _)| m.eq_ignore_ascii_case(&step.method))
                    {
                        self.emit_removed_spelling_diag(
                            format!(
                                "RemovedSpelling: '.{}()' is removed per SPEC.md Appendix B; use '{template}' instead.",
                                step.method
                            ),
                            loc.line,
                            loc.column,
                            template.to_string(),
                            format!("use '{template}'"),
                        );
                    }
                    if step.method.eq_ignore_ascii_case("quantize") {
                        self.validate_quantize_method_tag(&step.args, env);
                    }
                    let opt_named = (!step.named_args.is_empty()).then_some(&step.named_args);
                    self.check_removed_special_method_forms(
                        &dummy_receiver,
                        &step.method,
                        &step.args,
                        opt_named,
                        loc,
                        env,
                    );
                    self.validate_method_tag_args(&step.method, &step.args, opt_named, loc);
                    let allow_hold = !step.method.eq_ignore_ascii_case("arp")
                        && !step.method.eq_ignore_ascii_case("gate")
                        && Self::callee_allows_hold_param(&step.method, env);
                    self.check_removed_named_arg_keys_filtered(&step.named_args, false, allow_hold);
                    for a in &step.args {
                        self.check_removed_patterns_and_exprs(a, env);
                    }
                    for v in step.named_args.values() {
                        self.check_removed_patterns_and_exprs(v, env);
                    }
                }
            }
        }
    }

    fn check_removed_in_song_row(&mut self, row: &crate::ast::SongRow) {
        use crate::ast::{SongClipProp, SongRow};
        match row {
            SongRow::Automation(lane) => {
                if lane.target.contains('.') {
                    let leaf = lane
                        .target
                        .rsplit('.')
                        .next()
                        .unwrap_or(lane.target.as_str());
                    if let Some(rep) = Self::removed_param_replacement(leaf) {
                        self.emit_removed_spelling_diag(
                            format!(
                                "RemovedSpelling: parameter '{leaf}' in song lane '{}' is removed per SPEC.md Appendix B; use '{rep}' instead.",
                                lane.target
                            ),
                            lane.loc.line,
                            lane.loc.column,
                            rep.to_string(),
                            format!("use '{rep}'"),
                        );
                    }
                }
            }
            SongRow::Section(sec) => {
                for entry in &sec.props {
                    if let SongClipProp::Custom { key, .. } = &entry.prop
                        && let Some(rep) = Self::removed_param_replacement(key)
                    {
                        self.emit_removed_spelling_diag(
                            format!(
                                "RemovedSpelling: clip property '{key}:' in 'song {{ }}' is removed per SPEC.md Appendix B; use '{rep}:' instead."
                            ),
                            sec.loc.line,
                            sec.loc.column,
                            rep.to_string(),
                            format!("use '{rep}:'"),
                        );
                    }
                }
            }
            SongRow::Track(trk) => {
                for entry in &trk.props {
                    if let SongClipProp::Custom { key, .. } = &entry.prop
                        && let Some(rep) = Self::removed_param_replacement(key)
                    {
                        self.emit_removed_spelling_diag(
                            format!(
                                "RemovedSpelling: clip property '{key}:' in 'song {{ }}' is removed per SPEC.md Appendix B; use '{rep}:' instead."
                            ),
                            trk.loc.line,
                            trk.loc.column,
                            rep.to_string(),
                            format!("use '{rep}:'"),
                        );
                    }
                }
            }
            _ => {}
        }
    }

    fn check_shader_fn_stmt_for_stem_n(&mut self, stmt: &Statement) {
        match stmt {
            Statement::Declaration { init: Some(e), .. }
            | Statement::ExpressionStatement { expression: e, .. }
            | Statement::Return { value: Some(e), .. } => self.check_shader_expr_for_stem_n(e),
            Statement::Assignment { target, value, .. } => {
                self.check_shader_expr_for_stem_n(target);
                self.check_shader_expr_for_stem_n(value);
            }
            _ => {}
        }
    }

    fn check_shader_expr_for_stem_n(&mut self, expr: &Expression) {
        match expr {
            Expression::Identifier { name, loc } if is_removed_stem_n_ident(name) => {
                self.emit_removed_spelling_diag(
                    format!(
                        "RemovedSpelling: '{name}' shader stem binding is removed per SPEC.md Appendix B; use track features like 'kick.env' or 'bass.rms' instead."
                    ),
                    loc.line,
                    loc.column,
                    "kick.env".to_string(),
                    "use '<track>.env' or '<track>.rms'".to_string(),
                );
            }
            Expression::MemberAccess { object, .. } => self.check_shader_expr_for_stem_n(object),
            Expression::FunctionCall {
                args, named_args, ..
            } => {
                for a in args {
                    self.check_shader_expr_for_stem_n(a);
                }
                if let Some(n) = named_args {
                    for a in n.values() {
                        self.check_shader_expr_for_stem_n(a);
                    }
                }
            }
            Expression::MethodCall {
                object,
                args,
                named_args,
                ..
            } => {
                self.check_shader_expr_for_stem_n(object);
                for a in args {
                    self.check_shader_expr_for_stem_n(a);
                }
                if let Some(n) = named_args {
                    for a in n.values() {
                        self.check_shader_expr_for_stem_n(a);
                    }
                }
            }
            Expression::BinaryExpression { left, right, .. } => {
                self.check_shader_expr_for_stem_n(left);
                self.check_shader_expr_for_stem_n(right);
            }
            Expression::UnaryExpression { argument, .. } => {
                self.check_shader_expr_for_stem_n(argument);
            }
            _ => {}
        }
    }
}

fn is_removed_stem_n_ident(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("stem") else {
        return false;
    };
    let digits = rest.strip_prefix('_').unwrap_or(rest);
    matches!(digits, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8")
}

#[must_use]
pub(super) fn effective_engine_val_and_bounds(
    canonical: &str,
    p_key: &str,
    def: &audio_engine::graph::ParameterDefinition,
    si_value: f64,
    is_db_unit: bool,
    is_freq_unit: bool,
) -> (f64, f64, f64) {
    const NORM_CUTOFF_MIN_HZ: f64 = 10.0;
    const NORM_CUTOFF_MAX_HZ: f64 = 22_050.0;
    let effective_si =
        if is_db_unit && crate::audio_engine_bridge::is_linear_amplitude_param(canonical, p_key) {
            f64::from(audio_engine::fast_math::db_to_linear(si_value as f32))
        } else {
            si_value
        };
    let engine_val = f64::from(
        crate::audio_engine_bridge::wiring_and_params::scale_scalar_engine_parameter(
            canonical,
            p_key,
            effective_si,
        ),
    );
    let (min, max) = if def.unit.is_empty() && def.max <= 1.0 && is_freq_unit {
        (NORM_CUTOFF_MIN_HZ, NORM_CUTOFF_MAX_HZ)
    } else if matches!(p_key, "res" | "resonance") && def.min > 0.0 {
        (0.0, f64::from(def.max))
    } else {
        (f64::from(def.min), f64::from(def.max))
    };
    (engine_val, min, max)
}
