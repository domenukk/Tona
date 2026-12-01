//! `ML.70c` Round-3 strict diagnostics for `preset` declarations, active kit track scopes,
//! non-shader `fn` bodies, `->` modulation pipes, `.duck(...)` targets, and `#section`
//! parameter assignments/ramps (`R3-F01` & `R3-F04`).

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashSet;

use super::{Environment, Evaluator, Expression, RuntimeValue, SEVERITY_ERROR, SourceLocation};
use crate::types::{PresetBody, Statement};

pub type EnvRootCtorCall<'a> = (
    alloc::borrow::Cow<'a, str>,
    Option<&'a hashbrown::HashMap<String, Expression>>,
    &'a SourceLocation,
);

/// Kit used when a script selects none.
const DEFAULT_KIT_NAME: &str = "default";

/// Environment key prefix recording drum voices absent from the explicitly selected kit(s).
const MISSING_KIT_VOICE_PREFIX: &str = "__missing_kit_voice__";

/// Portable kit drum voice names pre-seeded by the default toolkit (`stdlib/drums/kits.tona`).
const DEFAULT_KIT_DRUM_VOICES: &[&str] = &[
    "kick", "snare", "clap", "rim", "hat_c", "hat_o", "hats", "hats_c", "hats_o", "ride", "crash",
    "tom", "tom_lo", "tom_hi", "perc", "shaker", "brk",
];

impl Evaluator {
    /// Returns the diagnostic message when `name` is a portable drum voice missing from the
    /// explicitly selected `kit:` (`stdlib/drums/kits.tona` lines 5–6).
    #[must_use]
    pub(crate) fn missing_kit_voice_diag_message(name: &str, env: &Environment) -> Option<String> {
        let key = format!("{MISSING_KIT_VOICE_PREFIX}{}", name.to_ascii_lowercase());
        match env.get(&key) {
            Some(RuntimeValue::Str(msg)) => Some(msg.clone()),
            _ => None,
        }
    }

    /// Builds a diagnostic child scope seeded with the active `KitPreset` instruments
    /// (`DEFAULT_PRESET` when no kit is selected, or the selected `kit:` / `use #kit` voices) so
    /// `is_known_track_or_binding` accepts only voices actually instantiated in the active kit.
    #[must_use]
    pub(crate) fn build_diag_env_with_active_kits(
        stmts: &[Statement],
        env: &Environment,
    ) -> Environment {
        let mut active_kits: Vec<String> = Vec::new();
        Self::collect_kit_names_in_stmts(stmts, &mut active_kits);
        let explicit_kit_selected = !active_kits.is_empty();
        // The default kit applies only when the script selects no kit of its own; an explicit
        // kit replaces it, so voices missing from that kit stay errors (stdlib/drums/kits.tona).
        if !explicit_kit_selected {
            active_kits.push(DEFAULT_KIT_NAME.to_string());
        }
        let mut diag_env = env.child_scope_with_capacity(32);
        Self::collect_diag_array_literals_in_stmts(stmts, &mut diag_env);
        super::param_bounds::seed_diag_scalar_quantities_in_stmts(stmts, &mut diag_env);
        let mut kit_bindings: HashSet<String> = HashSet::new();
        let mut available_voices: Vec<String> = Vec::new();
        let mut last_kit_display = String::new();

        for kit_raw in &active_kits {
            let clean = kit_raw
                .trim()
                .trim_start_matches(['#', ':'])
                .to_ascii_lowercase();
            let resolved_clean = env
                .resolve_symbol(&clean)
                .trim()
                .trim_start_matches(['#', ':'])
                .to_ascii_lowercase();
            last_kit_display.clone_from(&clean);

            if clean != DEFAULT_KIT_NAME
                && let Some(RuntimeValue::Macro { body }) = env
                    .get_case_insensitive(&resolved_clean)
                    .or_else(|| env.get_case_insensitive(&clean))
                && let crate::types::MacroBody::Block(kit_stmts) = body.as_ref()
            {
                Self::collect_kit_macro_voices(
                    kit_stmts,
                    &mut diag_env,
                    &mut kit_bindings,
                    &mut available_voices,
                );
                continue;
            }

            let preset = if clean == DEFAULT_KIT_NAME {
                Some(crate::evaluator::kits::lookup_preset(DEFAULT_KIT_NAME))
            } else {
                crate::evaluator::kits::KIT_ALIASES
                    .iter()
                    .find(|(aliases, _)| {
                        aliases.contains(&clean.as_str())
                            || aliases.contains(&resolved_clean.as_str())
                    })
                    .map(|(_, p)| *p)
            };
            if let Some(p) = preset {
                for inst in p.instruments {
                    kit_bindings.insert(inst.id.to_ascii_lowercase());
                    if (inst.module_type == crate::evaluator::constants::MODULE_DRUM_MACHINE
                        || inst.module_type == "Sampler")
                        && !available_voices
                            .iter()
                            .any(|v| v.eq_ignore_ascii_case(inst.id))
                    {
                        available_voices.push(inst.id.to_string());
                    }
                    if matches!(
                        diag_env.get(inst.id),
                        None | Some(RuntimeValue::SynthDefinition { .. })
                    ) {
                        diag_env.set(
                            inst.id.to_string(),
                            RuntimeValue::NodeRef(inst.id.to_string()),
                        );
                    }
                }
            }
        }

        if explicit_kit_selected && !kit_bindings.is_empty() {
            let mut user_declared: HashSet<String> = HashSet::new();
            Self::collect_user_declared_bindings(stmts, &mut user_declared);
            let voices_label = if available_voices.is_empty() {
                let mut sorted: Vec<&str> = kit_bindings.iter().map(String::as_str).collect();
                sorted.sort_unstable();
                sorted.join(", ")
            } else {
                available_voices.join(", ")
            };
            for &voice in DEFAULT_KIT_DRUM_VOICES {
                if !kit_bindings.contains(voice) && !user_declared.contains(voice) {
                    diag_env.set(
                        format!("{MISSING_KIT_VOICE_PREFIX}{voice}"),
                        RuntimeValue::Str(format!(
                            "Drum voice '{voice}' is not in kit '#{last_kit_display}' (available voices: {voices_label})."
                        )),
                    );
                }
            }
        }

        for shader_fn in Self::collect_shader_function_names(stmts) {
            diag_env.set(
                Self::shader_fn_env_key(&shader_fn),
                RuntimeValue::Bool(true),
            );
        }
        for stmt in stmts {
            if let Statement::PresetDef {
                name,
                params,
                body,
                loc,
            } = stmt
            {
                match body {
                    PresetBody::Instrument(expr) => {
                        if !matches!(
                            diag_env.get(name),
                            Some(RuntimeValue::SynthDefinition { .. })
                        ) {
                            diag_env.set(
                                name.clone(),
                                RuntimeValue::SynthDefinition {
                                    name: name.clone(),
                                    params: params.clone(),
                                    body: alloc::vec![Statement::ExpressionStatement {
                                        expression: expr.clone(),
                                        loc: loc.clone(),
                                    }],
                                    lexical_env: None,
                                },
                            );
                        }
                    }
                    PresetBody::Fragment(steps) => {
                        let fx_val = RuntimeValue::FxPreset {
                            name: name.clone(),
                            steps: Self::encode_fx_preset_diag_steps(params, steps, loc),
                        };
                        diag_env.set(format!("__fx_preset__{name}"), fx_val.clone());
                        if !matches!(
                            diag_env.get(name),
                            Some(RuntimeValue::SynthDefinition { .. })
                        ) {
                            diag_env.set(name.clone(), fx_val);
                        }
                    }
                }
            }
        }
        diag_env
    }

    #[must_use]
    fn encode_fx_preset_diag_steps(
        params: &[(String, Option<Expression>)],
        steps: &[crate::types::FxStep],
        loc: &SourceLocation,
    ) -> Vec<crate::types::FxStep> {
        let mut stored = Vec::with_capacity(steps.len() + usize::from(!params.is_empty()));
        if !params.is_empty() {
            let mut param_defaults = hashbrown::HashMap::new();
            let mut param_order = Vec::with_capacity(params.len());
            for (p_name, p_def) in params {
                param_order.push(Expression::StringLiteral {
                    value: p_name.clone(),
                    loc: loc.clone(),
                });
                if let Some(def_expr) = p_def {
                    param_defaults.insert(p_name.clone(), def_expr.clone());
                }
            }
            stored.push(crate::types::FxStep {
                method: "__preset_params__".to_string(),
                args: param_order,
                named_args: param_defaults,
            });
        }
        stored.extend(steps.iter().cloned());
        stored
    }

    fn collect_kit_macro_voices(
        stmts: &[Statement],
        diag_env: &mut Environment,
        kit_bindings: &mut HashSet<String>,
        available_voices: &mut Vec<String>,
    ) {
        for stmt in stmts {
            match stmt {
                Statement::Declaration { kind, name, .. } => {
                    let low = name.to_ascii_lowercase();
                    kit_bindings.insert(low.clone());
                    if (kind == "kit_voice" || DEFAULT_KIT_DRUM_VOICES.contains(&low.as_str()))
                        && !available_voices
                            .iter()
                            .any(|v| v.eq_ignore_ascii_case(name))
                    {
                        available_voices.push(name.clone());
                    }
                    if matches!(
                        diag_env.get(name),
                        None | Some(RuntimeValue::SynthDefinition { .. })
                    ) {
                        diag_env.set(name.clone(), RuntimeValue::NodeRef(name.clone()));
                    }
                }
                Statement::ExpressionStatement {
                    expression: Expression::FunctionCall { args, .. },
                    ..
                } => {
                    for arg in args {
                        if let Expression::Block { statements, .. } = arg {
                            Self::collect_kit_macro_voices(
                                statements,
                                diag_env,
                                kit_bindings,
                                available_voices,
                            );
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn collect_user_declared_bindings(stmts: &[Statement], out: &mut HashSet<String>) {
        for stmt in stmts {
            match stmt {
                Statement::Declaration { name, init, .. } => {
                    let is_self_clone = matches!(
                        init,
                        Some(Expression::Identifier { name: src, .. })
                            if src.as_str().eq_ignore_ascii_case(name)
                    );
                    if !is_self_clone {
                        out.insert(name.to_ascii_lowercase());
                    }
                }
                Statement::Assignment {
                    target: Expression::Identifier { name, .. },
                    value,
                    ..
                } => {
                    let is_self_assign = matches!(
                        value,
                        Expression::Identifier { name: src, .. }
                            if src.as_str().eq_ignore_ascii_case(name.as_str())
                    );
                    if !is_self_assign {
                        out.insert(name.as_str().to_ascii_lowercase());
                    }
                }
                Statement::LoopStatement { body, .. }
                | Statement::ModuleDef { body, .. }
                | Statement::TestBlock { body, .. } => {
                    Self::collect_user_declared_bindings(body, out);
                }
                Statement::ExpressionStatement {
                    expression: Expression::FunctionCall { args, .. },
                    ..
                } => {
                    for arg in args {
                        if let Expression::Block { statements, .. } = arg {
                            Self::collect_user_declared_bindings(statements, out);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) fn collect_kit_names_in_stmts(
        stmts: &[Statement],
        out: &mut alloc::vec::Vec<String>,
    ) {
        for stmt in stmts {
            match stmt {
                Statement::GlobalSetting { setting, value, .. }
                    if matches!(
                        setting.to_ascii_lowercase().as_str(),
                        "kit" | "genre" | "template" | "preset"
                    ) =>
                {
                    if let Some(k) = Self::extract_kit_name_expr(value, false) {
                        out.push(k);
                    }
                }
                Statement::Use { source, .. } => {
                    if let Some(k) = Self::extract_kit_name_expr(source, true) {
                        out.push(k);
                    }
                }
                Statement::ExpressionStatement {
                    expression:
                        Expression::FunctionCall {
                            callee,
                            args,
                            named_args,
                            ..
                        },
                    ..
                } => {
                    let c_low = callee.to_ascii_lowercase();
                    if matches!(c_low.as_str(), "kit" | "use" | "load_kit")
                        && let Some(first) = args.first()
                        && let Some(k) = Self::extract_kit_name_expr(first, c_low == "use")
                    {
                        out.push(k);
                    }
                    if let Some(n_args) = named_args
                        && let Some(k_expr) = n_args.get("kit")
                        && let Some(k) = Self::extract_kit_name_expr(k_expr, false)
                    {
                        out.push(k);
                    }
                    for a in args {
                        if let Expression::Block { statements, .. } = a {
                            Self::collect_kit_names_in_stmts(statements, out);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    #[must_use]
    fn extract_kit_name_expr(expr: &Expression, from_use_stmt: bool) -> Option<String> {
        let raw = match expr {
            Expression::SymbolTag { tag, .. } => tag.as_str(),
            Expression::Identifier { name, .. } => name.as_str(),
            Expression::StringLiteral { value, .. } if !from_use_stmt => value.as_str(),
            _ => return None,
        };
        let is_vs_path = raw.rsplit_once('.').is_some_and(|(_, ext)| {
            ext.eq_ignore_ascii_case("tona") || ext.eq_ignore_ascii_case("vs")
        });
        if raw.contains('/') || raw.contains('\\') || is_vs_path {
            return None;
        }
        let clean = raw
            .trim()
            .trim_start_matches(['#', ':'])
            .to_ascii_lowercase();
        (!clean.is_empty()).then_some(clean)
    }

    #[must_use]
    pub(super) fn member_access_dotted_path(expr: &Expression) -> Option<String> {
        match expr {
            Expression::Identifier { name, .. } => Some(name.to_string()),
            Expression::MemberAccess {
                object, property, ..
            } => {
                let prefix = Self::member_access_dotted_path(object)?;
                Some(format!("{prefix}.{property}"))
            }
            _ => None,
        }
    }

    pub(super) fn validate_known_chain_method(
        &mut self,
        method: &str,
        loc: &SourceLocation,
        env: &Environment,
    ) {
        if Self::is_known_chain_or_node_method(method, env) {
            return;
        }
        let line = loc.line.max(1);
        let col = loc.column.max(1);
        if self.diagnostics.iter().any(|d| {
            d.line == line && d.column == col && d.message.contains(&format!("'.{method}()'"))
        }) {
            return;
        }
        let m_low = method.to_ascii_lowercase();
        let sug = crate::evaluator::methods::find_closest_method_suggestion(&m_low);
        self.emit_strict_diag(
            format!("Unknown chained method '.{method}()'; did you mean '.{sug}()'?"),
            line,
            col,
            SEVERITY_ERROR,
            Some(sug),
            None,
        );
    }

    #[must_use]
    pub(super) fn is_known_chain_or_node_method(method: &str, env: &Environment) -> bool {
        if method == "__preset_params__"
            || method == crate::parser::CALL_INVOKE_METHOD
            || method == crate::parser::ARRAY_INDEX_METHOD
        {
            return true;
        }
        let m_low = method.to_ascii_lowercase();
        if crate::audio_engine_bridge::is_known_audio_module(&m_low) {
            return true;
        }
        if crate::evaluator::constants::METHOD_DOCUMENTATION
            .iter()
            .any(|(m, _)| m.eq_ignore_ascii_case(&m_low))
        {
            return true;
        }
        if crate::evaluator::constants::REMOVED_METHODS
            .iter()
            .any(|(m, _)| m.eq_ignore_ascii_case(&m_low))
        {
            return true;
        }
        if [
            crate::evaluator::constants::MACRO_MELODIC,
            crate::evaluator::constants::MACRO_PUNCH_IN,
            crate::evaluator::constants::MACRO_FOUR,
            crate::evaluator::constants::MACRO_OFFBEATS,
            crate::evaluator::constants::MACRO_SIXTEENTHS,
            crate::evaluator::constants::MACRO_EIGHTHS,
        ]
        .iter()
        .any(|group| group.iter().any(|m| m.eq_ignore_ascii_case(&m_low)))
        {
            return true;
        }
        if env.get(&format!("__fx_preset__{method}")).is_some() || env.get(method).is_some() {
            return true;
        }
        is_builtin_chain_method_alias(&m_low)
    }

    pub(super) fn validate_duck_method_args(&mut self, args: &[Expression], env: &Environment) {
        for arg in args {
            if let Expression::Identifier { name, loc } = arg
                && !self.is_known_track_or_binding(name.as_str(), env)
            {
                self.emit_strict_diag(
                    format!("Unknown sidechain duck target '{name}' (SPEC.md §10, §20)."),
                    loc.line,
                    loc.column,
                    SEVERITY_ERROR,
                    None,
                    None,
                );
            }
        }
    }

    pub(super) fn validate_pipe_statement_diag(
        &mut self,
        source: &Expression,
        operator: &str,
        destination: &Expression,
        chain: &[crate::types::PipeHop],
        env: &Environment,
    ) {
        if chain.is_empty() {
            self.validate_single_pipe_hop(source, operator, destination, env);
        } else {
            for hop in chain {
                self.validate_single_pipe_hop(&hop.source, &hop.operator, &hop.destination, env);
            }
        }
    }

    fn validate_single_pipe_hop(
        &mut self,
        source: &Expression,
        operator: &str,
        destination: &Expression,
        env: &Environment,
    ) {
        self.validate_pipe_self_loop(source, destination);
        for endpoint in [source, destination] {
            if let Some(call) = Self::root_ctor_call_full_in_env(endpoint, env) {
                self.validate_ctor_call(
                    &call.callee,
                    call.args,
                    call.named_args,
                    call.loc,
                    endpoint.location(),
                    env,
                );
            }
        }
        self.validate_chain_calls_in_expr(source, env);
        self.validate_chain_calls_in_expr(destination, env);
        self.validate_pipe_source_identifiers(source, env);
        let is_dotted_gt =
            operator == ">" && matches!(destination, Expression::MemberAccess { .. });
        if operator == "->" || is_dotted_gt {
            if let Some(dotted) = Self::member_access_dotted_path(destination) {
                let leaf = dotted.rsplit('.').next().unwrap_or("");
                let has_intermediate_dot = dotted
                    .split_once('.')
                    .is_some_and(|(_, rest)| rest.contains('.'));
                let is_named_routing_port = matches!(
                    leaf.to_ascii_lowercase().as_str(),
                    "sidechain" | "sc" | "carrier" | "modulator" | "in" | "input"
                ) || (is_dotted_gt
                    && !has_intermediate_dot
                    && Self::root_receiver_ident(destination)
                        .and_then(|(root, _)| {
                            let resolved = self.resolve_node_key(root, env);
                            self.nodes.get(resolved.as_ref())
                        })
                        .is_some_and(|cfg| {
                            let canon = crate::audio_engine_bridge::resolve_canonical_module(
                                &cfg.module_type,
                            );
                            crate::audio_engine_bridge::resolve_automatable_parameter(&canon, leaf)
                                .is_some()
                        }));
                if is_named_routing_port {
                    if let Some((root, rloc)) = Self::root_receiver_ident(destination)
                        && !self.is_known_track_or_binding(root, env)
                    {
                        self.emit_strict_diag(
                            format!("Unknown track '{root}' in routing '{dotted}'."),
                            rloc.line,
                            rloc.column,
                            SEVERITY_ERROR,
                            None,
                            None,
                        );
                    }
                } else {
                    self.validate_param_target_path(
                        &dotted,
                        destination.location(),
                        env,
                        if operator == "->" {
                            "modulation pipe"
                        } else {
                            "routing pipe"
                        },
                    );
                }
            } else if let Some((root, rloc)) = Self::root_receiver_ident(destination)
                && !self.is_known_track_or_binding(root, env)
                && !Self::is_known_ctor(root, env)
            {
                self.emit_strict_diag(
                    format!("Unknown destination '{root}' in modulation pipe."),
                    rloc.line,
                    rloc.column,
                    SEVERITY_ERROR,
                    None,
                    None,
                );
            }
        } else if let Some((root, rloc)) = Self::root_receiver_ident(destination)
            && !self.is_known_track_or_binding(root, env)
            && !Self::is_known_ctor(root, env)
        {
            self.emit_strict_diag(
                format!("Unknown routing destination '{root}'."),
                rloc.line,
                rloc.column,
                SEVERITY_ERROR,
                None,
                None,
            );
        }
    }

    fn validate_pipe_source_identifiers(&mut self, expr: &Expression, env: &Environment) {
        match expr {
            Expression::Identifier { name, loc } => {
                if !self.is_known_track_or_binding(name.as_str(), env)
                    && !Self::is_known_ctor(name.as_str(), env)
                {
                    self.emit_strict_diag(
                        format!("Unknown source or modulator '{name}' in routing pipe."),
                        loc.line,
                        loc.column,
                        SEVERITY_ERROR,
                        None,
                        None,
                    );
                }
            }
            Expression::MemberAccess { object, .. } => {
                self.validate_pipe_source_identifiers(object, env);
            }
            Expression::BinaryExpression { left, right, .. } => {
                self.validate_pipe_source_identifiers(left, env);
                self.validate_pipe_source_identifiers(right, env);
            }
            Expression::UnaryExpression { argument, .. } => {
                self.validate_pipe_source_identifiers(argument, env);
            }
            Expression::MethodCall { object, .. }
                if Self::root_ctor_call_in_env(expr, env).is_none() =>
            {
                self.validate_pipe_source_identifiers(object, env);
            }
            _ => {}
        }
    }

    #[must_use]
    fn resolve_module_expr_path(expr: &Expression, env: &Environment) -> Option<String> {
        match expr {
            Expression::Identifier { name, .. } => {
                matches!(env.get(name.as_str()), Some(RuntimeValue::Module(_)))
                    .then(|| name.to_string())
            }
            Expression::MemberAccess {
                object, property, ..
            } => {
                let prefix = Self::resolve_module_expr_path(object, env)?;
                let mut cur_env = env;
                for seg in prefix.split('.') {
                    let Some(RuntimeValue::Module(m_env)) = cur_env.get(seg) else {
                        return None;
                    };
                    cur_env = m_env;
                }
                matches!(
                    cur_env.get(property.as_str()),
                    Some(RuntimeValue::Module(_))
                )
                .then(|| format!("{prefix}.{property}"))
            }
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn is_module_qualified_call(expr: &Expression, env: &Environment) -> bool {
        matches!(
            expr,
            Expression::MethodCall { object, .. }
                if Self::resolve_module_expr_path(object, env).is_some()
        )
    }

    #[must_use]
    pub(crate) fn root_ctor_call_in_env<'a>(
        expr: &'a Expression,
        env: &Environment,
    ) -> Option<EnvRootCtorCall<'a>> {
        let call = Self::root_ctor_call_full_in_env(expr, env)?;
        Some((call.callee, call.named_args, call.loc))
    }

    #[must_use]
    pub(super) fn root_ctor_call_full_in_env<'a>(
        expr: &'a Expression,
        env: &Environment,
    ) -> Option<super::preset_param_sinks::CtorCallDiag<'a>> {
        let mut cur = expr;
        loop {
            match cur {
                Expression::MethodCall { method, .. }
                    if method == crate::parser::CALL_INVOKE_METHOD
                        || method == crate::parser::ARRAY_INDEX_METHOD =>
                {
                    return None;
                }
                Expression::MethodCall { object, .. }
                    if !Self::is_module_qualified_call(cur, env) =>
                {
                    cur = object.as_ref();
                }
                Expression::BinaryExpression { operator, left, .. }
                    if matches!(operator.as_str(), ">" | "<~" | "<+>") =>
                {
                    cur = left.as_ref();
                }
                _ => break,
            }
        }
        match cur {
            Expression::FunctionCall {
                callee,
                args,
                named_args,
                loc,
            } => Some(super::preset_param_sinks::CtorCallDiag {
                callee: alloc::borrow::Cow::Borrowed(callee.as_str()),
                args: args.as_slice(),
                named_args: named_args.as_ref(),
                loc,
            }),
            Expression::MethodCall {
                object,
                method,
                args,
                named_args,
                loc,
            } => {
                let mod_path = Self::resolve_module_expr_path(object, env)?;
                let full_name = format!("{mod_path}.{method}");
                if matches!(
                    Self::resolve_dotted_module_member(&full_name, env),
                    Some(
                        RuntimeValue::Function { .. }
                            | RuntimeValue::Lambda { .. }
                            | RuntimeValue::Macro { .. }
                    )
                ) {
                    return None;
                }
                Some(super::preset_param_sinks::CtorCallDiag {
                    callee: alloc::borrow::Cow::Owned(full_name),
                    args: args.as_slice(),
                    named_args: named_args.as_ref(),
                    loc,
                })
            }
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn resolve_synth_def_in_modules_with_env<'a>(
        mod_type: &str,
        env: &'a Environment,
    ) -> Option<(super::SynthDefParts<'a>, Option<&'a Environment>)> {
        const MAX_MODULE_NEST_DEPTH: usize = 4;
        Self::resolve_synth_def_in_modules_bounded(mod_type, env, MAX_MODULE_NEST_DEPTH)
    }

    #[must_use]
    fn resolve_synth_def_in_modules_bounded<'a>(
        mod_type: &str,
        env: &'a Environment,
        depth_left: usize,
    ) -> Option<(super::SynthDefParts<'a>, Option<&'a Environment>)> {
        if let Some((parts, le)) = Self::resolve_synth_def_with_env(mod_type, env) {
            return Some((parts, le.or(Some(env))));
        }
        if depth_left == 0 {
            return None;
        }
        for (_, val) in env.frame_entries() {
            if let RuntimeValue::Module(m_env) = val
                && let Some(found) =
                    Self::resolve_synth_def_in_modules_bounded(mod_type, m_env, depth_left - 1)
            {
                return Some(found);
            }
        }
        None
    }

    #[must_use]
    pub(crate) fn is_valid_param_in_env_depth(
        mod_type: &str,
        param: &str,
        env: &Environment,
        search_modules: bool,
    ) -> bool {
        if Self::removed_dotted_or_leaf_param_replacement(param).is_some() {
            return false;
        }
        let resolved = if search_modules {
            Self::resolve_synth_def_in_modules_with_env(mod_type, env)
        } else {
            Self::resolve_synth_def_with_env(mod_type, env)
        };
        if let Some(((params, body), def_lex_env)) = resolved {
            if params
                .iter()
                .any(|(formal, _)| formal.eq_ignore_ascii_case(param))
            {
                return true;
            }
            let next_env = def_lex_env.unwrap_or(env);
            for s in body {
                if let Statement::ExpressionStatement { expression, .. }
                | Statement::Declaration {
                    init: Some(expression),
                    ..
                } = s
                    && let Some((inner_callee, _, _)) =
                        Self::root_ctor_call_in_env(expression, next_env)
                    && !inner_callee.eq_ignore_ascii_case(mod_type)
                {
                    return Self::is_valid_param_in_env_depth(&inner_callee, param, next_env, true);
                }
            }
            return false;
        }
        Self::is_valid_param(mod_type, param)
    }

    #[must_use]
    pub(super) fn is_rooted_at_fn_param(expr: &Expression, env: &Environment) -> bool {
        let mut cur = expr;
        loop {
            match cur {
                Expression::Identifier { name, .. } => {
                    return env.get(&format!("__fn_param__{name}")).is_some();
                }
                Expression::MethodCall { object, .. } | Expression::MemberAccess { object, .. } => {
                    cur = object.as_ref();
                }
                _ => return false,
            }
        }
    }

    pub(super) fn validate_non_shader_fn_body(
        &mut self,
        params: &[String],
        body: &[Statement],
        env: &Environment,
        sections: &HashSet<String>,
    ) {
        let mut fn_env = env.child_scope_with_capacity(params.len() * 3 + body.len());
        for p in params {
            fn_env.set(p.clone(), RuntimeValue::Bool(true));
            fn_env.set(format!("__fn_param__{p}"), RuntimeValue::Bool(true));
            super::param_bounds::clear_diag_scalar_quantity(p, &mut fn_env);
        }
        for s in body {
            match s {
                Statement::Declaration {
                    name,
                    module_type,
                    init,
                    ..
                } => {
                    self.validate_statement_diagnostics_body(s, &fn_env, sections, true);
                    fn_env.set(name.clone(), RuntimeValue::Bool(true));
                    super::param_bounds::sync_diag_scalar_quantity_binding(
                        name,
                        module_type.as_deref(),
                        init.as_ref(),
                        &mut fn_env,
                    );
                    if init.as_ref().is_some_and(|rhs| {
                        Self::is_rooted_at_fn_param(rhs, &fn_env)
                            || Self::root_ctor_call_in_env(rhs, &fn_env).is_some()
                    }) {
                        fn_env.set(format!("__fn_param__{name}"), RuntimeValue::Bool(true));
                    }
                }
                Statement::Assignment {
                    target: Expression::Identifier { name, .. },
                    value,
                    ..
                } => {
                    self.validate_statement_diagnostics_body(s, &fn_env, sections, true);
                    fn_env.set(name.to_string(), RuntimeValue::Bool(true));
                    super::param_bounds::sync_diag_scalar_quantity_binding(
                        name.as_str(),
                        None,
                        Some(value),
                        &mut fn_env,
                    );
                    if Self::is_rooted_at_fn_param(value, &fn_env)
                        || Self::root_ctor_call_in_env(value, &fn_env).is_some()
                    {
                        fn_env.set(format!("__fn_param__{name}"), RuntimeValue::Bool(true));
                    }
                }
                _ => {
                    self.validate_statement_diagnostics_body(s, &fn_env, sections, true);
                }
            }
        }
    }

    pub(crate) fn validate_member_assignment_unit_and_range(
        &mut self,
        dotted: &str,
        value: &Expression,
        env: &Environment,
    ) {
        self.validate_member_assignment_unit_and_range_opts(dotted, value, env, false);
    }

    pub(crate) fn validate_member_assignment_unit_and_range_opts(
        &mut self,
        dotted: &str,
        value: &Expression,
        env: &Environment,
        enforce_range: bool,
    ) {
        let Some((root, rest)) = dotted.trim().split_once('.') else {
            return;
        };
        let leaf = rest.rsplit('.').next().unwrap_or(rest);
        if Self::removed_param_replacement(leaf).is_some() {
            return;
        }
        let resolved_root = self.resolve_node_key(root, env).into_owned();
        if rest.contains('.') {
            let segs: Vec<&str> = rest.split('.').collect();
            let last_sel = segs[segs.len() - 2];
            let stage_base = last_sel.split('#').next().unwrap_or(last_sel);
            let is_drum_subpad =
                crate::audio_engine_bridge::drum_params::is_known_drum_voice(stage_base)
                    && (crate::audio_engine_bridge::drum_params::is_known_drum_voice(root)
                        || self.nodes.get(&resolved_root).is_some_and(|cfg| {
                            Self::resolve_canonical_module_in_env(&cfg.module_type, env)
                                == crate::types::constants::MODULE_DRUM_MACHINE
                        }));
            if is_drum_subpad {
                self.validate_single_param_unit_and_range_opts_in_env(
                    root,
                    crate::types::constants::MODULE_DRUM_MACHINE,
                    leaf,
                    value,
                    enforce_range,
                    Some(env),
                );
            } else if Self::is_valid_param_in_env(stage_base, leaf, env) {
                let tail_opt = match env.get(root) {
                    Some(RuntimeValue::NodeRef(id)) => Some(id.as_str()),
                    _ => Some(resolved_root.as_str()),
                };
                let canonical = tail_opt
                    .and_then(|tid| self.find_device_in_chain(tid, last_sel))
                    .and_then(|sid| self.nodes.get(&sid))
                    .map_or_else(
                        || Self::resolve_canonical_module_in_env(stage_base, env),
                        |cfg| Self::resolve_canonical_module_in_env(&cfg.module_type, env),
                    );
                let eff_canon =
                    if matches!(
                        canonical.as_str(),
                        crate::types::constants::MODULE_LOW_PASS
                            | crate::types::constants::MODULE_HIGH_PASS
                    ) && matches!(leaf.trim().to_ascii_lowercase().as_str(), "drv" | "drive")
                    {
                        crate::types::constants::MODULE_LADDER_FILTER
                    } else {
                        canonical.as_str()
                    };
                self.validate_single_param_unit_and_range_opts_in_env(
                    stage_base,
                    eff_canon,
                    leaf,
                    value,
                    enforce_range,
                    Some(env),
                );
            }
            return;
        }
        let needs_env = matches!(
            value,
            Expression::Choose { .. }
                | Expression::Identifier { .. }
                | Expression::UnaryExpression { .. }
        );
        if root.eq_ignore_ascii_case("master") || root.eq_ignore_ascii_case("out") {
            if needs_env {
                self.validate_single_param_unit_and_range_opts_in_env(
                    root,
                    "MasterBus",
                    leaf,
                    value,
                    enforce_range,
                    Some(env),
                );
            } else {
                self.validate_single_param_unit_and_range_opts(
                    root,
                    "MasterBus",
                    leaf,
                    value,
                    enforce_range,
                );
            }
            return;
        }
        if self.voice_configs.contains_key(&resolved_root) || self.voice_configs.contains_key(root)
        {
            if needs_env {
                self.validate_single_param_unit_and_range_opts_in_env(
                    "Voice",
                    "Voice",
                    leaf,
                    value,
                    enforce_range,
                    Some(env),
                );
            } else {
                self.validate_single_param_unit_and_range_opts(
                    "Voice",
                    "Voice",
                    leaf,
                    value,
                    enforce_range,
                );
            }
            return;
        }
        let prefix = format!("{resolved_root}_");
        let matched_mod = self
            .nodes
            .get(&resolved_root)
            .filter(|cfg| Self::is_valid_param_in_env(&cfg.module_type, leaf, env))
            .map(|cfg| cfg.module_type.clone())
            .or_else(|| {
                self.nodes
                    .iter()
                    .find(|(id, cfg)| {
                        cfg.module_type != "MacroTarget"
                            && (*id == &resolved_root || id.starts_with(&prefix))
                            && Self::is_valid_param_in_env(&cfg.module_type, leaf, env)
                    })
                    .map(|(_, cfg)| cfg.module_type.clone())
            });
        if let Some(mod_type) = matched_mod {
            let canonical = Self::resolve_canonical_module_in_env(&mod_type, env);
            self.validate_single_param_unit_and_range_opts_in_env(
                &mod_type,
                &canonical,
                leaf,
                value,
                enforce_range,
                Some(env),
            );
        }
    }
}

const BUILTIN_CHAIN_METHOD_ALIASES: &str = "from_sample stem channel ch aux out mute unmute solo unsolo bypass unbypass duck send set param band1 band2 band3 morph_xy tempo_ramp bpm_ramp gain_db db adsr envelope vibrato dive open close play play_chord steps step pattern arp arpeggiate euclid euclidean roll snare_roll build four four_on_floor four_on_the_floor 4 offbeat drone walk on hits hit note notes line sixteenths 16 eighths 8 syncopate shuffle acid micro_loop tail_hold prenote 3t trigger every chords chord progression melody degrees bend grace triplets trill riff stab harmonize humanize nudge sidechain automate reverse rev invert inv transpose shift rotate slice slice_range chop slice_to_drum_rack take drop retrograde_invert ri stretch quantize intervals palindrome linger jux ratchet sometimes often rarely degrade_by degrade interleave mask alternate clamp drop_rests vel velocity gain_vel crescendo swell decrescendo fade_vel dynamics accent filter map map_velocity drop2 spread fast slow octave up down voice_lead voicing harp comp slop stack swing detune append speed with clone derive mix drv drive gain pan vol volume room damp feedback fb frequency freq width wid pitch cutoff res resonance attack decay sustain release sp1200 mpc jazz_warmth mellow rhodes";

#[must_use]
fn is_builtin_chain_method_alias(m_low: &str) -> bool {
    BUILTIN_CHAIN_METHOD_ALIASES
        .split_whitespace()
        .any(|w| w == m_low)
}
