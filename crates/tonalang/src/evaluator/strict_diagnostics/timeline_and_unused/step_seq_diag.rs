//! Step-sequenced parameter automation array, staged parameter path, macro target, and static
//! weighted `choose(...)` diagnostics (`SPEC.md` §1, §5, §8.2, §11, §20).

use super::{Environment, Evaluator, Expression, RuntimeValue, SEVERITY_ERROR, SourceLocation};

const NON_PARAM_STEP_SEQ_METHODS: &[&str] = &[
    "play",
    "play_chord",
    "play_chords",
    "steps",
    "step",
    "pattern",
    "arp",
    "arpeggiate",
    "follow",
    "drone",
    "walk",
    "euclid",
    "euclidean",
    "chords",
    "chord",
    "progression",
    "melody",
    "degrees",
    "degree_pattern",
    "notes",
    "note",
    "trigger",
    "line",
    "riff",
    "stab",
    "hits",
    "hit",
    "on",
    "backbeat",
    "roll",
    "snare_roll",
    "build",
    "four",
    "4",
    "four_on_the_floor",
    "four_on_floor",
    "offbeat",
    "offbeats",
    "off",
    "every",
    "repeat",
    "16ths",
    "sixteenths",
    "16",
    "8ths",
    "eighths",
    "8",
    "bend",
    "grace",
    "prenote",
    "triplets",
    "triplet",
    "3t",
    "trill",
    "phrase",
    "expressive",
    "slide",
    "strum",
    "harp",
    "comp",
    "voicing",
    "slop",
    "slice",
    "slices",
    "chop",
    "vel",
    "vels",
    "velocity",
    "velocities",
    "gate",
    "gates",
    "accent",
    "accents",
    "duck",
    "sidechain",
    "send",
    "with",
    "clone",
    "derive",
    "seq",
    "sequence",
    "set",
    "automate",
    "ramp",
    "sweep",
    "harmonize",
    "humanize",
    "quantize",
];

#[must_use]
fn static_const_f64(expr: &Expression, env: &Environment) -> Option<f64> {
    match expr {
        Expression::NumberLiteral { value, .. } => Some(*value),
        Expression::UnaryExpression {
            operator, argument, ..
        } if operator == "-" => static_const_f64(argument, env).map(|v| -v),
        Expression::BinaryExpression {
            operator,
            left,
            right,
            ..
        } => {
            let l = static_const_f64(left, env)?;
            let r = static_const_f64(right, env)?;
            match operator.as_str() {
                "+" => Some(l + r),
                "-" => Some(l - r),
                "*" => Some(l * r),
                "/" => Some(l / r),
                _ => None,
            }
        }
        Expression::Identifier { name, .. } => match env.get(name) {
            Some(RuntimeValue::Number(n)) => Some(*n),
            _ => None,
        },
        _ => None,
    }
}

#[must_use]
fn is_rest_or_hold_step_expr(expr: &Expression) -> bool {
    let Expression::Identifier { name, .. } = expr else {
        return false;
    };
    let trimmed = name.trim();
    matches!(trimmed, "_" | "~" | "-" | "." | "rest")
        || (trimmed.starts_with('_')
            && trimmed.len() > 1
            && trimmed[1..].chars().all(|c| c.is_ascii_digit()))
}

impl Evaluator {
    pub(super) fn validate_static_choose_weights_in_env(
        &mut self,
        choices: &[Expression],
        weights: Option<&[Expression]>,
        loc: &SourceLocation,
        env: &Environment,
    ) {
        if let Some(weight_exprs) = weights {
            if let Some(ws) = weight_exprs
                .iter()
                .map(|w| static_const_f64(w, env))
                .collect::<Option<Vec<f64>>>()
            {
                self.validate_choose_weights(choices.len(), &ws, loc);
            }
            return;
        }
        if choices.len() == 2 {
            let opt_len = match &choices[0] {
                Expression::ArrayLiteral { elements, .. } => Some(elements.len()),
                Expression::Identifier { name, .. } => match env.get(name) {
                    Some(RuntimeValue::Array(items)) => Some(items.len()),
                    _ => None,
                },
                _ => None,
            };
            let opt_ws: Option<Vec<f64>> = match &choices[1] {
                Expression::ArrayLiteral { elements, .. } => {
                    elements.iter().map(|w| static_const_f64(w, env)).collect()
                }
                Expression::Identifier { name, .. } => match env.get(name) {
                    Some(RuntimeValue::Array(vals))
                        if vals.iter().all(|v| matches!(v, RuntimeValue::Number(_))) =>
                    {
                        Some(vals.iter().map(RuntimeValue::as_f64).collect())
                    }
                    _ => None,
                },
                _ => None,
            };
            if let (Some(len), Some(ws)) = (opt_len, opt_ws) {
                self.validate_choose_weights(len, &ws, loc);
            }
        }
    }

    #[must_use]
    fn is_valid_stage_on_track(
        &self,
        root: &str,
        resolved_root: &str,
        stage_base: &str,
        env: &Environment,
    ) -> bool {
        let is_drum_root = crate::audio_engine_bridge::drum_params::is_known_drum_voice(root)
            || self.nodes.get(resolved_root).is_some_and(|cfg| {
                crate::audio_engine_bridge::resolve_canonical_module(&cfg.module_type)
                    == crate::types::constants::MODULE_DRUM_MACHINE
            });
        if is_drum_root && crate::audio_engine_bridge::drum_params::is_known_drum_voice(stage_base)
        {
            return true;
        }
        if stage_base != "__preset_params__"
            && stage_base != crate::parser::CALL_INVOKE_METHOD
            && stage_base != crate::parser::ARRAY_INDEX_METHOD
            && Self::is_known_chain_or_node_method(stage_base, env)
        {
            return true;
        }
        let cand = alloc::format!("{resolved_root}_{stage_base}");
        let cand_prefix = alloc::format!("{cand}_");
        self.nodes.keys().any(|k| {
            k.eq_ignore_ascii_case(&cand)
                || k.trim_end_matches(|c: char| c.is_ascii_digit())
                    .eq_ignore_ascii_case(&cand)
                || (k.ends_with(|c: char| c.is_ascii_digit())
                    && k.trim_end_matches(|c: char| c.is_ascii_digit())
                        .eq_ignore_ascii_case(&cand_prefix))
        })
    }

    pub(in crate::evaluator::strict_diagnostics) fn validate_param_step_seq_element(
        &mut self,
        dotted: &str,
        el: &Expression,
        env: &Environment,
    ) {
        if is_rest_or_hold_step_expr(el) {
            return;
        }
        match el {
            Expression::BinaryExpression { operator, left, .. }
                if matches!(operator.as_str(), "*" | "/") =>
            {
                self.validate_param_step_seq_element(dotted, left, env);
            }
            Expression::ParamLock { target, .. } => {
                self.validate_param_step_seq_element(dotted, target, env);
            }
            Expression::SliceTransform { index, loc, .. } => {
                let num_expr = Expression::NumberLiteral {
                    value: *index as f64,
                    unit: None,
                    loc: loc.clone(),
                };
                self.validate_member_assignment_unit_and_range_opts(dotted, &num_expr, env, true);
            }
            Expression::ArrayLiteral { elements, .. } => {
                for sub_el in elements {
                    self.validate_param_step_seq_element(dotted, sub_el, env);
                }
            }
            Expression::Sweep { from, to, .. } => {
                self.validate_param_step_seq_element(dotted, from, env);
                self.validate_param_step_seq_element(dotted, to, env);
            }
            _ => {
                self.validate_member_assignment_tag_value(dotted, el, env);
                self.validate_member_assignment_unit_and_range_opts(dotted, el, env, true);
            }
        }
    }

    #[must_use]
    fn is_track_node_receiver(&self, root_ident: &str, env: &Environment) -> bool {
        if matches!(root_ident.to_ascii_lowercase().as_str(), "master" | "out") {
            return true;
        }
        if matches!(env.get(root_ident), Some(RuntimeValue::NodeRef(_))) {
            return true;
        }
        self.nodes.contains_key(root_ident) || self.voice_configs.contains_key(root_ident)
    }

    #[must_use]
    fn step_seq_runtime_item_to_diag_expr(item: &RuntimeValue, loc: &SourceLocation) -> Expression {
        match item {
            RuntimeValue::ParamLocked { base, params }
                if params.contains_key(crate::evaluator::values::PARAM_DB_UNIT_TAG) =>
            {
                Expression::NumberLiteral {
                    value: base.as_f64(),
                    unit: Some("db".to_string()),
                    loc: loc.clone(),
                }
            }
            RuntimeValue::ParamLocked { base, .. } => {
                Self::step_seq_runtime_item_to_diag_expr(base, loc)
            }
            RuntimeValue::Array(sub) => Expression::ArrayLiteral {
                elements: sub
                    .iter()
                    .map(|el| Self::step_seq_runtime_item_to_diag_expr(el, loc))
                    .collect(),
                loc: loc.clone(),
            },
            RuntimeValue::Str(s) => {
                let trimmed = s.trim();
                if matches!(trimmed, "_" | "~" | "-" | "." | "rest") {
                    Expression::Identifier {
                        name: trimmed.into(),
                        loc: loc.clone(),
                    }
                } else if let Some(info) = crate::theory::parse_note(trimmed) {
                    Expression::NoteLiteral {
                        note: trimmed.to_string(),
                        midi: info.midi,
                        freq: info.freq,
                        loc: loc.clone(),
                    }
                } else {
                    match trimmed.parse::<f64>() {
                        Ok(num) => Expression::NumberLiteral {
                            value: num,
                            unit: None,
                            loc: loc.clone(),
                        },
                        Err(err) => {
                            tracing::debug!(token = %trimmed, error = %err, "Treating step-seq runtime string as symbol tag");
                            Expression::SymbolTag {
                                tag: trimmed.trim_start_matches('#').to_string(),
                                loc: loc.clone(),
                            }
                        }
                    }
                }
            }
            other => Expression::NumberLiteral {
                value: other.as_f64(),
                unit: None,
                loc: loc.clone(),
            },
        }
    }

    #[must_use]
    pub(in crate::evaluator::strict_diagnostics) fn extract_step_seq_elements(
        expr: &Expression,
        env: &Environment,
    ) -> Option<Vec<Expression>> {
        const DIAG_ARRAY_AST_PREFIX: &str = "__diag_array_ast__";
        match expr {
            Expression::ArrayLiteral { elements, .. } => Some(elements.clone()),
            Expression::BinaryExpression { operator, left, .. }
                if matches!(operator.as_str(), "*" | "/") =>
            {
                Self::extract_step_seq_elements(left, env)
            }
            Expression::Identifier { name, loc } => {
                let ast_key = alloc::format!("{DIAG_ARRAY_AST_PREFIX}{name}");
                if let Some(RuntimeValue::Macro { body }) = env.get(&ast_key)
                    && let crate::types::MacroBody::Transform(Expression::ArrayLiteral {
                        elements,
                        ..
                    }) = body.as_ref()
                {
                    return Some(elements.clone());
                }
                if let Some(RuntimeValue::Array(items)) = env.get(name.as_str()) {
                    return Some(
                        items
                            .iter()
                            .map(|item| Self::step_seq_runtime_item_to_diag_expr(item, loc))
                            .collect(),
                    );
                }
                None
            }
            _ => None,
        }
    }

    pub(crate) fn validate_method_param_step_seq_diag(
        &mut self,
        inner_obj: &Expression,
        inner_method: &str,
        inner_args: &[Expression],
        loc: &SourceLocation,
        env: &Environment,
    ) {
        if !matches!(
            inner_obj,
            Expression::MemberAccess { .. } | Expression::Identifier { .. }
        ) {
            return;
        }
        if inner_args.len() != 1 {
            return;
        }
        let Some(elements) = inner_args
            .first()
            .and_then(|arg| Self::extract_step_seq_elements(arg, env))
        else {
            return;
        };
        let m_low = inner_method.to_ascii_lowercase();
        if NON_PARAM_STEP_SEQ_METHODS.contains(&m_low.as_str()) {
            return;
        }
        let Some(prefix) = Self::member_access_dotted_path(inner_obj) else {
            return;
        };
        let root_ident = prefix.split('.').next().unwrap_or(prefix.as_str());
        if matches!(
            env.get(root_ident),
            Some(RuntimeValue::Module(_) | RuntimeValue::Array(_) | RuntimeValue::Pattern(_))
        ) {
            return;
        }
        if !self.is_track_node_receiver(root_ident, env)
            && !crate::audio_engine_bridge::drum_params::is_known_drum_voice(root_ident)
        {
            return;
        }
        if matches!(inner_obj, Expression::Identifier { .. }) {
            let resolved_root = self.resolve_node_key(root_ident, env);
            if self.is_drum_target(resolved_root.as_ref())
                && crate::audio_engine_bridge::drum_params::is_known_drum_voice(&m_low)
            {
                return;
            }
        }
        let dotted = alloc::format!("{prefix}.{inner_method}");
        let errs_before = self
            .diagnostics
            .iter()
            .filter(|d| d.severity == SEVERITY_ERROR)
            .count();
        self.validate_param_target_path(&dotted, loc, env, "parameter step sequence");
        let errs_after = self
            .diagnostics
            .iter()
            .filter(|d| d.severity == SEVERITY_ERROR)
            .count();
        if errs_after == errs_before {
            for el in &elements {
                self.validate_param_step_seq_element(&dotted, el, env);
            }
        }
    }

    fn validate_staged_param_target_path(
        &mut self,
        trimmed: &str,
        root: &str,
        rest: &str,
        loc: &SourceLocation,
        env: &Environment,
        context_label: &str,
    ) {
        let resolved_root = self.resolve_node_key(root, env).into_owned();
        let segs: Vec<&str> = rest.split('.').collect();
        let leaf = segs.last().copied().unwrap_or(rest);
        let concrete_chain_tail = match env.get(root) {
            Some(RuntimeValue::NodeRef(tail_id)) => {
                let start_id = if self.nodes.contains_key(tail_id) {
                    tail_id.as_str()
                } else {
                    resolved_root.as_str()
                };
                Some(crate::evaluator::routing_graph::find_chain_tail(
                    start_id,
                    &self.nodes,
                    &self.connections,
                ))
            }
            _ => None,
        };
        for &stage_sel in &segs[..segs.len() - 1] {
            let stage_base = stage_sel.split('#').next().unwrap_or(stage_sel);
            let invalid_stage_idx = stage_sel
                .split_once('#')
                .is_some_and(|(_, idx)| idx.trim().parse::<usize>().is_ok_and(|n| n == 0));
            let missing_in_concrete_chain = (stage_sel.contains('#')
                || context_label == "track copy override")
                && concrete_chain_tail
                    .as_deref()
                    .is_some_and(|tail| self.find_device_in_chain(tail, stage_sel).is_none());
            if invalid_stage_idx
                || missing_in_concrete_chain
                || !self.is_valid_stage_on_track(root, &resolved_root, stage_base, env)
            {
                self.emit_strict_diag(
                    format!(
                        "Unknown device stage '{stage_sel}' on track '{root}' in {context_label} '{trimmed}'."
                    ),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    None,
                    None,
                );
                return;
            }
        }
        let last_sel = segs[segs.len() - 2];
        let last_stage_base = last_sel.split('#').next().unwrap_or(last_sel);
        if !Self::is_valid_param_in_env(last_stage_base, leaf, env) {
            let sug = Self::find_closest_param_suggestion(last_stage_base, leaf);
            self.emit_strict_diag(
                format!(
                    "Unrecognized parameter '{leaf}' on device '{last_stage_base}' in {context_label} '{trimmed}'; did you mean '{sug}'?"
                ),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                Some(sug),
                None,
            );
        }
    }

    pub(crate) fn validate_param_target_path(
        &mut self,
        path: &str,
        loc: &SourceLocation,
        env: &Environment,
        context_label: &str,
    ) {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return;
        }
        let Some((root, rest)) = trimmed.split_once('.') else {
            if !matches!(trimmed.to_ascii_lowercase().as_str(), "bpm" | "meter")
                && !self.is_known_track_or_binding(trimmed, env)
            {
                self.emit_strict_diag(
                    format!("Unknown automation target '{trimmed}' in {context_label}."),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    None,
                    None,
                );
            }
            return;
        };
        if !self.is_known_track_or_binding(root, env) {
            let msg = Self::missing_kit_voice_diag_message(root, env).unwrap_or_else(|| {
                format!("Unknown track '{root}' in {context_label} '{trimmed}'.")
            });
            self.emit_strict_diag(msg, loc.line, loc.column, SEVERITY_ERROR, None, None);
            return;
        }
        let leaf = rest.rsplit('.').next().unwrap_or(rest);
        if let Some(rep) = Self::removed_param_replacement(leaf) {
            let already_emitted = self.diagnostics.iter().any(|d| {
                d.code == Some(crate::types::DiagnosticCode::RemovedSpelling)
                    && d.line == loc.line
                    && d.column == loc.column
            });
            if !already_emitted {
                self.emit_removed_spelling_diag(
                    format!(
                        "RemovedSpelling: parameter '{leaf}' in {context_label} '{trimmed}' is removed per SPEC.md Appendix B; use '{rep}' instead."
                    ),
                    loc.line,
                    loc.column,
                    rep.to_string(),
                    format!("use '{rep}'"),
                );
            }
            return;
        }
        if rest.contains('.') {
            self.validate_staged_param_target_path(trimmed, root, rest, loc, env, context_label);
            return;
        }
        let resolved_root = self.resolve_node_key(root, env);
        if !self.is_valid_root_or_chain_leaf(root, resolved_root.as_ref(), leaf, env) {
            let mod_hint = self
                .nodes
                .get(resolved_root.as_ref())
                .map_or("", |n| n.module_type.as_str());
            let sug = Self::find_closest_param_suggestion(mod_hint, leaf);
            self.emit_strict_diag(
                format!(
                    "Unrecognized parameter '{leaf}' on track '{root}' in {context_label} '{trimmed}'; did you mean '{sug}'?"
                ),
                loc.line,
                loc.column,
                SEVERITY_ERROR,
                Some(sug),
                None,
            );
        }
    }

    #[must_use]
    fn is_valid_root_or_chain_leaf(
        &self,
        root: &str,
        resolved_root: &str,
        leaf: &str,
        env: &Environment,
    ) -> bool {
        if root.eq_ignore_ascii_case("master") || root.eq_ignore_ascii_case("out") {
            return Self::is_valid_param("MasterBus", leaf);
        }
        let valid_voice = (self.voice_configs.contains_key(resolved_root)
            || self.voice_configs.contains_key(root))
            && Self::is_valid_param("Voice", leaf);
        if valid_voice {
            return true;
        }
        let prefix = format!("{resolved_root}_");
        let is_drum_filter_only_key = matches!(
            leaf.to_ascii_lowercase().as_str(),
            "cutoff" | "res" | "resonance" | "lpf" | "hpf"
        );
        let valid_node = self
            .nodes
            .iter()
            .filter(|(id, cfg)| {
                cfg.module_type != "MacroTarget"
                    && (*id == resolved_root || id.starts_with(&prefix))
            })
            .any(|(_, cfg)| {
                let canon = Self::resolve_canonical_module_in_env(&cfg.module_type, env);
                if canon == crate::types::constants::MODULE_DRUM_MACHINE && is_drum_filter_only_key
                {
                    return false;
                }
                Self::is_valid_param_in_env(&cfg.module_type, leaf, env)
            });
        if valid_node {
            return true;
        }
        let chain_tail = crate::evaluator::routing_graph::find_chain_tail(
            resolved_root,
            &self.nodes,
            &self.connections,
        );
        self.find_stage_in_chain(&chain_tail, leaf)
            .or_else(|| match env.get(root) {
                Some(crate::evaluator::RuntimeValue::NodeRef(id)) => {
                    self.find_stage_in_chain(id, leaf)
                }
                _ => None,
            })
            .is_some_and(|stage_id| self.is_non_generator_cutoff_filter(&stage_id))
    }

    pub(crate) fn validate_macro_def_diag(
        &mut self,
        macro_def: &crate::ast::MacroDef,
        env: &Environment,
    ) {
        for tgt in &macro_def.targets {
            let errs_before = self
                .diagnostics
                .iter()
                .filter(|d| d.severity == SEVERITY_ERROR)
                .count();
            self.validate_param_target_path(
                &tgt.path,
                tgt.min.location(),
                env,
                &format!("macro '{}'", macro_def.name),
            );
            let errs_after = self
                .diagnostics
                .iter()
                .filter(|d| d.severity == SEVERITY_ERROR)
                .count();
            if errs_after == errs_before {
                self.validate_member_assignment_tag_value(&tgt.path, &tgt.min, env);
                self.validate_member_assignment_unit_and_range_opts(&tgt.path, &tgt.min, env, true);
                self.validate_member_assignment_tag_value(&tgt.path, &tgt.max, env);
                self.validate_member_assignment_unit_and_range_opts(&tgt.path, &tgt.max, env, true);
            }
        }
    }
}
