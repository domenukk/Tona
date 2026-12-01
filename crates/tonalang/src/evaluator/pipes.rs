//! Audio signal routing, inline parameter modulation extraction, and pipe chain evaluation.

use super::{
    ALIAS_DELAY, ALIAS_REVERB, AUTO_FILTER_SUFFIX, AudioConnection, Environment, Evaluator,
    Expression, NODE_ECHO, NODE_SPACE, PARAM_CUTOFF, PARAM_RESONANCE, PARAM_SC, PARAM_SIDECHAIN,
    RuntimeValue, String, ToString, Vec, format, routing_graph,
};

struct PipeModTerm {
    src: RuntimeValue,
    scale: Option<f64>,
    via: Option<String>,
}

enum ModExprDecomp {
    Modulated {
        terms: Vec<PipeModTerm>,
        offset: Option<f64>,
    },
    Scalar(RuntimeValue),
    Fallback,
}

impl Evaluator {
    #[must_use]
    fn resolve_bus_alias_id<'a>(&self, raw_id: &'a str) -> &'a str {
        if raw_id == ALIAS_REVERB
            && !self.nodes.contains_key(ALIAS_REVERB)
            && self.nodes.contains_key(NODE_SPACE)
        {
            NODE_SPACE
        } else if raw_id == ALIAS_DELAY
            && !self.nodes.contains_key(ALIAS_DELAY)
            && self.nodes.contains_key(NODE_ECHO)
        {
            NODE_ECHO
        } else {
            raw_id
        }
    }

    pub(crate) fn connect_audio_nodes(&mut self, source_id: &str, target_id: &str) {
        let src_actual = self.resolve_bus_alias_id(source_id);
        let tgt_actual = self.resolve_bus_alias_id(target_id);

        let tgt_pre = self.resolve_audio_chain_entry(tgt_actual, src_actual);
        let src_effective = self.resolve_audio_chain_exit(src_actual, &tgt_pre);
        let tgt_entry = self.resolve_audio_chain_entry(tgt_actual, &src_effective);

        let is_non_audio_sink = self
            .nodes
            .get(&tgt_entry)
            .is_some_and(|n| routing_graph::is_non_audio_sink_module(&n.module_type));

        if !is_non_audio_sink {
            if src_effective == tgt_entry {
                self.diagnostics.push(
                    crate::types::Diagnostic::new(
                        format!(
                            "Audio routing self-loop: `{src_effective} -> {tgt_entry}` cannot \
                             connect a node to itself (would create a zero-delay feedback loop \
                             and silence the voice). Route into a separate effect or bus instead."
                        ),
                        self.current_call_loc.line,
                        self.current_call_loc.column,
                        crate::types::constants::SEVERITY_ERROR,
                    )
                    .with_code(crate::types::DiagnosticCode::AudioFeedbackLoop),
                );
                return;
            }
            if Self::audio_path_reaches(&self.connections, &tgt_entry, &src_effective) {
                self.diagnostics.push(
                    crate::types::Diagnostic::new(
                        format!(
                            "Audio routing feedback cycle: `{src_effective} -> {tgt_entry}` \
                             closes a zero-delay audio loop back to `{src_effective}`. Remove \
                             the cyclic pipe or use an effect with built-in feedback (e.g. `Delay`)."
                        ),
                        self.current_call_loc.line,
                        self.current_call_loc.column,
                        crate::types::constants::SEVERITY_ERROR,
                    )
                    .with_code(crate::types::DiagnosticCode::AudioFeedbackLoop),
                );
                return;
            }
        }

        if !is_non_audio_sink && self.explicitly_routed_sources.insert(src_effective.clone()) {
            self.connections.retain(|c| {
                c.source_id != src_effective
                    || c.is_modulation
                    || c.target_param.is_some()
                    || self
                        .nodes
                        .get(&c.target_id)
                        .is_some_and(|n| routing_graph::is_non_audio_sink_module(&n.module_type))
            });
        }
        if !self
            .connections
            .iter()
            .any(|c| c.source_id == src_effective && c.target_id == tgt_entry && !c.is_modulation)
        {
            self.connections
                .push(AudioConnection::audio(&src_effective, &tgt_entry));
        }
    }

    #[must_use]
    fn audio_path_reaches(connections: &[AudioConnection], start: &str, goal: &str) -> bool {
        let mut visited: hashbrown::HashSet<&str> = hashbrown::HashSet::new();
        let mut stack: Vec<&str> = Vec::new();
        stack.push(start);
        while let Some(cur) = stack.pop() {
            if cur == goal {
                return true;
            }
            if !visited.insert(cur) {
                continue;
            }
            for conn in connections {
                if !conn.is_modulation
                    && conn.target_param.is_none()
                    && conn.source_id == cur
                    && !visited.contains(conn.target_id.as_str())
                {
                    stack.push(conn.target_id.as_str());
                }
            }
        }
        false
    }

    #[must_use]
    fn has_numeric_stage_suffix(node_id: &str) -> bool {
        node_id.rsplit_once('_').is_some_and(|(prefix, digits)| {
            !prefix.is_empty() && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit())
        })
    }

    #[must_use]
    fn resolve_audio_chain_exit(&self, src_actual: &str, tgt_entry: &str) -> String {
        const MAX_INLINE_CHAIN_HOPS: usize = 32;
        if crate::types::constants::is_terminal_node(src_actual) || src_actual == tgt_entry {
            return src_actual.to_string();
        }
        let src_root =
            routing_graph::find_root_generator(src_actual, &self.nodes, &self.connections);
        let mut cur = src_actual;
        for _ in 0..MAX_INLINE_CHAIN_HOPS {
            let mut out = self.connections.iter().filter(|c| {
                c.source_id == cur
                    && !c.is_modulation
                    && c.target_param.is_none()
                    && c.source_port.is_none()
                    && !crate::types::constants::is_terminal_node(&c.target_id)
                    && !c.target_id.contains("_send_")
                    && !self
                        .nodes
                        .get(&c.target_id)
                        .is_some_and(|n| routing_graph::is_non_audio_sink_module(&n.module_type))
            });
            let (Some(only_out), None) = (out.next(), out.next()) else {
                break;
            };
            let next = only_out.target_id.as_str();
            let is_owned_next = next.starts_with(&format!("{cur}_"))
                || (!next.ends_with("_strip")
                    && Self::has_numeric_stage_suffix(next)
                    && (next.starts_with(&format!("{src_actual}_"))
                        || next.starts_with(&format!("{src_root}_"))));
            if next == tgt_entry
                || next == src_actual
                || !is_owned_next
                || self
                    .nodes
                    .get(next)
                    .is_none_or(|n| routing_graph::is_generator_module(&n.module_type))
            {
                break;
            }
            cur = next;
        }
        if cur == src_actual {
            let auto_filter_id = format!("{src_actual}{AUTO_FILTER_SUFFIX}");
            let is_connected_auto_filter = self.nodes.contains_key(&auto_filter_id)
                && tgt_entry != auto_filter_id
                && self.connections.iter().any(|c| {
                    c.source_id == src_actual
                        && c.target_id == auto_filter_id
                        && !c.is_modulation
                        && c.target_param.is_none()
                });
            if is_connected_auto_filter {
                return auto_filter_id;
            }
        }
        cur.to_string()
    }

    #[must_use]
    pub(crate) fn is_anonymous_module_node_id(node_id: &str, module_type: &str) -> bool {
        let Some((prefix, digits)) = node_id.rsplit_once('_') else {
            return false;
        };
        if prefix.is_empty() || digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        if crate::audio_engine_bridge::is_bus_constructor(prefix) {
            return true;
        }
        if !crate::audio_engine_bridge::is_known_audio_module(prefix) {
            return false;
        }
        let prefix_canon = crate::audio_engine_bridge::resolve_canonical_module(prefix);
        let mod_canon = crate::audio_engine_bridge::resolve_canonical_module(module_type);
        !mod_canon.is_empty() && prefix_canon == mod_canon
    }

    #[must_use]
    fn stage_out_precedes_incoming(&self, cur: &str, cur_out_target: &str) -> bool {
        let pos_out = self.connections.iter().position(|c| {
            c.source_id == cur
                && c.target_id == cur_out_target
                && !c.is_modulation
                && c.target_param.is_none()
        });
        let pos_in = self.connections.iter().position(|c| {
            c.target_id == cur
                && !c.is_modulation
                && c.target_param.is_none()
                && !c.source_id.contains("_send_")
                && !c.source_id.ends_with("_strip")
        });
        pos_out.is_some_and(|po| pos_in.is_none_or(|pi| po < pi))
    }

    #[must_use]
    fn traces_inline_stages_to_anonymous_ctor(&self, stage_id: &str, out_target: &str) -> bool {
        const MAX_INLINE_CHAIN_HOPS: usize = 32;
        let mut cur = stage_id;
        let mut cur_out_target = out_target;
        for _ in 0..MAX_INLINE_CHAIN_HOPS {
            let Some(cfg) = self.nodes.get(cur) else {
                return false;
            };
            if routing_graph::is_generator_module(&cfg.module_type) {
                return false;
            }
            if Self::is_anonymous_module_node_id(cur, &cfg.module_type) {
                return self.stage_out_precedes_incoming(cur, cur_out_target);
            }
            let mut inc = self.connections.iter().filter(|c| {
                c.target_id == cur
                    && !c.is_modulation
                    && c.target_param.is_none()
                    && c.source_port.is_none()
                    && !c.source_id.contains("_send_")
                    && !c.source_id.ends_with("_strip")
            });
            if let (Some(first), None) = (inc.next(), inc.next()) {
                let prev = first.source_id.as_str();
                if cur.starts_with(&format!("{prev}_")) {
                    cur_out_target = cur;
                    cur = prev;
                    continue;
                }
            }
            return Self::has_numeric_stage_suffix(cur)
                && self.stage_out_precedes_incoming(cur, cur_out_target);
        }
        false
    }

    #[must_use]
    fn is_inline_chain_stage_edge(&self, prev: &str, cur: &str) -> bool {
        let (Some(prev_cfg), Some(cur_cfg)) = (self.nodes.get(prev), self.nodes.get(cur)) else {
            return false;
        };
        if routing_graph::is_generator_module(&prev_cfg.module_type) {
            return false;
        }
        let mut prev_out = self.connections.iter().filter(|c| {
            c.source_id == prev
                && !c.is_modulation
                && c.target_param.is_none()
                && !crate::types::constants::is_terminal_node(&c.target_id)
                && !c.target_id.contains("_send_")
                && !self
                    .nodes
                    .get(&c.target_id)
                    .is_some_and(|n| routing_graph::is_non_audio_sink_module(&n.module_type))
        });
        let (Some(only_out), None) = (prev_out.next(), prev_out.next()) else {
            return false;
        };
        if only_out.target_id != cur {
            return false;
        }
        if cur.starts_with(&format!("{prev}_")) {
            return true;
        }
        if prev_cfg.params.contains_key("bus_members")
            && cur.rsplit_once('_').is_some_and(|(p, d)| {
                !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()) && p.contains('_')
            })
        {
            return true;
        }
        !Self::is_anonymous_module_node_id(cur, &cur_cfg.module_type)
            && self.traces_inline_stages_to_anonymous_ctor(prev, cur)
    }

    #[must_use]
    pub(crate) fn resolve_audio_chain_entry(&self, target_id: &str, src_effective: &str) -> String {
        const MAX_INLINE_CHAIN_HOPS: usize = 32;
        if crate::types::constants::is_terminal_node(target_id) || target_id == src_effective {
            return target_id.to_string();
        }
        let mut cur = target_id;
        for _ in 0..MAX_INLINE_CHAIN_HOPS {
            if self
                .nodes
                .get(cur)
                .and_then(|n| n.params.get("bus_members"))
                .and_then(serde_json::Value::as_array)
                .is_some_and(|arr| !arr.is_empty())
            {
                break;
            }
            let mut inc = self.connections.iter().filter(|c| {
                c.target_id == cur
                    && !c.is_modulation
                    && c.target_param.is_none()
                    && c.source_port.is_none()
                    && !c.source_id.contains("_send_")
                    && !c.source_id.ends_with("_strip")
            });
            let (Some(first), None) = (inc.next(), inc.next()) else {
                break;
            };
            let prev = first.source_id.as_str();
            if prev == src_effective
                || prev == target_id
                || !self.is_inline_chain_stage_edge(prev, cur)
            {
                break;
            }
            cur = prev;
        }
        cur.to_string()
    }

    /// Returns `true` if `val` represents a modulator source (`NodeRef`, `ParamTarget`, or an inline `Lfo(...)`/`Adsr(...)` object).
    fn is_modulator_value(val: &RuntimeValue) -> bool {
        match val {
            RuntimeValue::NodeRef(_) | RuntimeValue::ParamTarget { .. } => true,
            RuntimeValue::Object(map) => {
                map.contains_key("rate") || map.contains_key("attack") || map.contains_key("shape")
            }
            _ => false,
        }
    }

    /// Evaluates a node parameter expression, automatically extracting and wiring inline
    /// modulation expressions such as `cutoff: 800.hz + Lfo(2.hz) * 350.hz` and multi-modulator
    /// sums such as `pan: Lfo(2.hz) * 0.4 + Lfo(5.hz) * 0.4`.
    pub(crate) fn eval_node_param_with_inline_modulation(
        &mut self,
        module_type: &str,
        target_node_id: &str,
        param_key: &str,
        expr: &Expression,
        env: &mut Environment,
    ) -> RuntimeValue {
        const DEFAULT_MOD_SCALE: f64 = 1.0;
        const FALLBACK_DEFAULT_SI: f64 = 0.0;

        if let Some(linear_gain) =
            super::decibels::linear_gain_literal_in_env(module_type, param_key, expr, env)
        {
            return linear_gain;
        }
        if let Some(division_val) =
            super::decibels::tempo_synced_division_literal(module_type, param_key, expr, self.bpm)
        {
            return division_val;
        }
        if let Some(beat_bar_secs) = routing_graph::tempo_synced_beat_bar_time_literal(
            module_type,
            param_key,
            expr,
            self.bpm,
            self.beats_per_bar,
        ) {
            return beat_bar_secs;
        }
        if matches!(
            expr,
            Expression::BinaryExpression { .. } | Expression::UnaryExpression { .. }
        ) {
            match self.extract_pipe_modulation_terms(expr, Some((module_type, param_key)), env) {
                ModExprDecomp::Modulated { terms, offset } if !terms.is_empty() => {
                    let canonical =
                        crate::audio_engine_bridge::resolve_canonical_module(module_type);
                    let canonical_param = match param_key.to_ascii_lowercase().as_str() {
                        "cut" | "lpf" => PARAM_CUTOFF.to_string(),
                        "res" => PARAM_RESONANCE.to_string(),
                        other => {
                            crate::audio_engine_bridge::resolve_parameter_name(&canonical, other)
                        }
                    };
                    for term in terms {
                        let mod_id = match &term.src {
                            RuntimeValue::NodeRef(id) => id.clone(),
                            RuntimeValue::ParamTarget { node_id, .. } => node_id.clone(),
                            _ => routing_graph::create_inline_modulator(
                                &term.src,
                                &mut self.nodes,
                                &mut self.inline_counter,
                            ),
                        };
                        self.connections.push(AudioConnection {
                            source_id: mod_id,
                            source_port: None,
                            target_id: target_node_id.to_string(),
                            is_modulation: true,
                            target_param: Some(canonical_param.clone()),
                            mod_amount: Some(term.scale.unwrap_or(DEFAULT_MOD_SCALE)),
                            mod_offset: None,
                            mod_via: term.via,
                        });
                    }
                    let default_si = crate::audio_engine_bridge::module_registry()
                        .get_parameter_definition(&canonical, &canonical_param)
                        .map_or(FALLBACK_DEFAULT_SI, |def| {
                            let d = f64::from(def.default);
                            if def.unit_kind() == audio_engine::graph::ParamUnit::Milliseconds {
                                d / f64::from(
                                    audio_engine::graph::ParamUnit::MILLISECONDS_PER_SECOND,
                                )
                            } else {
                                d
                            }
                        });
                    return RuntimeValue::Number(offset.unwrap_or(default_si));
                }
                ModExprDecomp::Scalar(RuntimeValue::Number(n)) => return RuntimeValue::Number(n),
                ModExprDecomp::Scalar(_)
                | ModExprDecomp::Modulated { .. }
                | ModExprDecomp::Fallback => {}
            }
        }
        self.eval_expression(expr, env)
    }

    fn extract_pipe_modulation_terms(
        &mut self,
        expr: &Expression,
        param_ctx: Option<(&str, &str)>,
        env: &mut Environment,
    ) -> ModExprDecomp {
        const NEG_UNITY_SCALE: f64 = -1.0;
        const ZERO_F64: f64 = 0.0;
        const ONE_F64: f64 = 1.0;

        match expr {
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "+" || operator == "-" => {
                let l_dec = self.extract_pipe_modulation_terms(left, param_ctx, env);
                let r_dec = self.extract_pipe_modulation_terms(right, param_ctx, env);
                Self::combine_additive_mod_decomp(operator, l_dec, r_dec)
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "*" => {
                let l_dec = self.extract_pipe_modulation_terms(left, param_ctx, env);
                let r_dec = self.extract_pipe_modulation_terms(right, param_ctx, env);
                Self::combine_multiplicative_mod_decomp(l_dec, r_dec)
            }
            Expression::BinaryExpression {
                operator,
                left,
                right,
                ..
            } if operator == "/" => {
                let l_dec = self.extract_pipe_modulation_terms(left, param_ctx, env);
                let r_v = self.eval_expression(right, env);
                if let (ModExprDecomp::Modulated { mut terms, offset }, RuntimeValue::Number(div)) =
                    (l_dec, &r_v)
                    && *div != ZERO_F64
                {
                    let inv = ONE_F64 / *div;
                    for term in &mut terms {
                        term.scale = Some(term.scale.map_or(inv, |s| s * inv));
                    }
                    return ModExprDecomp::Modulated {
                        terms,
                        offset: offset.map(|o| o * inv),
                    };
                }
                ModExprDecomp::Fallback
            }
            Expression::UnaryExpression {
                operator, argument, ..
            } if operator == "-" => {
                if let Some((mod_type, param_key)) = param_ctx
                    && let Some(gain) =
                        super::decibels::linear_gain_literal_in_env(mod_type, param_key, expr, env)
                {
                    return ModExprDecomp::Scalar(gain);
                }
                match self.extract_pipe_modulation_terms(argument, param_ctx, env) {
                    ModExprDecomp::Modulated { mut terms, offset } => {
                        for term in &mut terms {
                            term.scale = Some(term.scale.map_or(NEG_UNITY_SCALE, |s| -s));
                        }
                        ModExprDecomp::Modulated {
                            terms,
                            offset: offset.map(|o| -o),
                        }
                    }
                    ModExprDecomp::Scalar(RuntimeValue::Number(n)) => {
                        ModExprDecomp::Scalar(RuntimeValue::Number(-n))
                    }
                    ModExprDecomp::Scalar(_) | ModExprDecomp::Fallback => ModExprDecomp::Fallback,
                }
            }
            _ => self.eval_leaf_mod_decomp(expr, param_ctx, env),
        }
    }

    fn eval_leaf_mod_decomp(
        &mut self,
        expr: &Expression,
        param_ctx: Option<(&str, &str)>,
        env: &mut Environment,
    ) -> ModExprDecomp {
        if let Some((mod_type, param_key)) = param_ctx {
            if let Some(gain) =
                super::decibels::linear_gain_literal_in_env(mod_type, param_key, expr, env)
            {
                return ModExprDecomp::Scalar(gain);
            }
            if let Some(div_val) =
                super::decibels::tempo_synced_division_literal(mod_type, param_key, expr, self.bpm)
            {
                return ModExprDecomp::Scalar(div_val);
            }
            if let Some(beat_bar_secs) = routing_graph::tempo_synced_beat_bar_time_literal(
                mod_type,
                param_key,
                expr,
                self.bpm,
                self.beats_per_bar,
            ) {
                return ModExprDecomp::Scalar(beat_bar_secs);
            }
        }
        let val = self.eval_expression(expr, env);
        if Self::is_modulator_value(&val) {
            ModExprDecomp::Modulated {
                terms: alloc::vec![PipeModTerm {
                    src: val,
                    scale: None,
                    via: None,
                }],
                offset: None,
            }
        } else {
            ModExprDecomp::Scalar(val)
        }
    }

    #[must_use]
    fn combine_additive_mod_decomp(
        operator: &str,
        l_dec: ModExprDecomp,
        r_dec: ModExprDecomp,
    ) -> ModExprDecomp {
        const NEG_UNITY_SCALE: f64 = -1.0;
        let is_sub = operator == "-";
        match (l_dec, r_dec) {
            (
                ModExprDecomp::Modulated {
                    mut terms,
                    offset: l_off,
                },
                ModExprDecomp::Modulated {
                    terms: r_terms,
                    offset: r_off,
                },
            ) => {
                for mut rt in r_terms {
                    if is_sub {
                        rt.scale = Some(rt.scale.map_or(NEG_UNITY_SCALE, |s| -s));
                    }
                    terms.push(rt);
                }
                let signed_r = r_off.map(|o| if is_sub { -o } else { o });
                let offset = match (l_off, signed_r) {
                    (Some(a), Some(b)) => Some(a + b),
                    (a, b) => a.or(b),
                };
                ModExprDecomp::Modulated { terms, offset }
            }
            (
                ModExprDecomp::Modulated { terms, offset },
                ModExprDecomp::Scalar(RuntimeValue::Number(r_num)),
            ) => {
                let delta = if is_sub { -r_num } else { r_num };
                ModExprDecomp::Modulated {
                    terms,
                    offset: Some(offset.map_or(delta, |o| o + delta)),
                }
            }
            (
                ModExprDecomp::Scalar(RuntimeValue::Number(l_num)),
                ModExprDecomp::Modulated { mut terms, offset },
            ) => {
                if is_sub {
                    for term in &mut terms {
                        term.scale = Some(term.scale.map_or(NEG_UNITY_SCALE, |s| -s));
                    }
                }
                let signed_off = offset.map_or(0.0, |o| if is_sub { -o } else { o });
                ModExprDecomp::Modulated {
                    terms,
                    offset: Some(l_num + signed_off),
                }
            }
            (
                ModExprDecomp::Scalar(RuntimeValue::Number(a)),
                ModExprDecomp::Scalar(RuntimeValue::Number(b)),
            ) => ModExprDecomp::Scalar(RuntimeValue::Number(if is_sub { a - b } else { a + b })),
            _ => ModExprDecomp::Fallback,
        }
    }

    #[must_use]
    fn combine_multiplicative_mod_decomp(
        l_dec: ModExprDecomp,
        r_dec: ModExprDecomp,
    ) -> ModExprDecomp {
        match (l_dec, r_dec) {
            (
                ModExprDecomp::Modulated { mut terms, offset },
                ModExprDecomp::Scalar(RuntimeValue::Number(scale)),
            )
            | (
                ModExprDecomp::Scalar(RuntimeValue::Number(scale)),
                ModExprDecomp::Modulated { mut terms, offset },
            ) => {
                for term in &mut terms {
                    term.scale = Some(term.scale.map_or(scale, |s| s * scale));
                }
                ModExprDecomp::Modulated {
                    terms,
                    offset: offset.map(|o| o * scale),
                }
            }
            (
                ModExprDecomp::Modulated { terms: mut lt, .. },
                ModExprDecomp::Modulated { terms: rt, .. },
            ) if lt.len() == 1
                && rt.len() == 1
                && matches!(lt[0].src, RuntimeValue::NodeRef(_))
                && matches!(rt[0].src, RuntimeValue::NodeRef(_)) =>
            {
                if let RuntimeValue::NodeRef(via_node) = &rt[0].src {
                    lt[0].via = Some(via_node.clone());
                }
                ModExprDecomp::Modulated {
                    terms: lt,
                    offset: None,
                }
            }
            (
                ModExprDecomp::Scalar(RuntimeValue::Number(a)),
                ModExprDecomp::Scalar(RuntimeValue::Number(b)),
            ) => ModExprDecomp::Scalar(RuntimeValue::Number(a * b)),
            _ => ModExprDecomp::Fallback,
        }
    }

    pub fn eval_pipe_chain(&mut self, chain: &[crate::types::PipeHop], env: &mut Environment) {
        let mut prev_dest: Option<RuntimeValue> = None;
        for hop in chain {
            let dest = if let Some(prev) = prev_dest.take() {
                let d = self.eval_expression(&hop.destination, env);
                self.connect_pipe_values(&prev, &d, None, None, None);
                d
            } else {
                let decomp = self.extract_pipe_modulation_terms(&hop.source, None, env);
                let d = self.eval_expression(&hop.destination, env);
                self.connect_decomposed_pipe_source(decomp, &hop.source, &d, env);
                d
            };
            prev_dest = Some(dest);
        }
    }

    pub fn eval_pipe_hop(
        &mut self,
        source_expr: &Expression,
        _op: &str,
        dest_expr: &Expression,
        env: &mut Environment,
    ) {
        let decomp = self.extract_pipe_modulation_terms(source_expr, None, env);
        let dest = self.eval_expression(dest_expr, env);
        self.connect_decomposed_pipe_source(decomp, source_expr, &dest, env);
    }

    fn connect_decomposed_pipe_source(
        &mut self,
        decomp: ModExprDecomp,
        source_expr: &Expression,
        dest: &RuntimeValue,
        env: &mut Environment,
    ) {
        match decomp {
            ModExprDecomp::Modulated { terms, offset } if !terms.is_empty() => {
                for (idx, term) in terms.into_iter().enumerate() {
                    let term_offset = if idx == 0 { offset } else { None };
                    self.connect_pipe_values(&term.src, dest, term.scale, term_offset, term.via);
                }
            }
            ModExprDecomp::Scalar(val) => {
                self.connect_pipe_values(&val, dest, None, None, None);
            }
            ModExprDecomp::Fallback | ModExprDecomp::Modulated { .. } => {
                let fallback = self.eval_expression(source_expr, env);
                self.connect_pipe_values(&fallback, dest, None, None, None);
            }
        }
    }

    #[must_use]
    pub(crate) fn is_non_generator_cutoff_filter(&self, node_id: &str) -> bool {
        let Some(node) = self.nodes.get(node_id) else {
            return false;
        };
        let canon = crate::audio_engine_bridge::resolve_canonical_module(&node.module_type);
        !canon.is_empty()
            && !matches!(
                canon.as_str(),
                crate::types::constants::MODULE_VST3 | crate::types::constants::MODULE_CLAP
            )
            && !routing_graph::is_generator_module(&node.module_type)
            && !crate::audio_engine_bridge::module_registry().is_generator(&canon)
            && crate::audio_engine_bridge::resolve_modulation_target_port(&canon, PARAM_CUTOFF)
                .is_some()
    }

    #[must_use]
    fn should_modulate_filter_cutoff_target(
        &self,
        src: &RuntimeValue,
        dest_node_id: &str,
        has_mod_meta: bool,
    ) -> bool {
        if !self.is_non_generator_cutoff_filter(dest_node_id) {
            return false;
        }
        if has_mod_meta {
            return true;
        }
        match src {
            RuntimeValue::NodeRef(s) => self.nodes.get(s).is_some_and(|n| {
                let canon_s = crate::audio_engine_bridge::resolve_canonical_module(&n.module_type);
                !canon_s.is_empty()
                    && crate::audio_engine_bridge::is_control_or_utility_module(&canon_s)
                    && !matches!(
                        canon_s.as_str(),
                        crate::types::constants::MODULE_MIXER
                            | audio_engine::modules::names::MODULE_AUDIO_CLIP
                            | audio_engine::modules::names::MODULE_LOOPER
                            | audio_engine::modules::names::MODULE_LIVE_LOOPER
                            | audio_engine::modules::names::MODULE_DJ_DECK
                            | audio_engine::modules::names::MODULE_DJ_REMIX_DECK
                            | audio_engine::modules::names::MODULE_DJ_STEMS
                            | audio_engine::modules::names::MODULE_DJ_STEMS_AUTO
                            | audio_engine::modules::names::MODULE_DJ_STEM_MIXER
                            | audio_engine::modules::names::MODULE_CUE_MIX
                            | audio_engine::modules::names::MODULE_EXTERNAL_HARDWARE_FX
                    )
            }),
            RuntimeValue::Object(_) => Self::is_modulator_value(src),
            _ => false,
        }
    }

    fn connect_pipe_values(
        &mut self,
        src: &RuntimeValue,
        dest: &RuntimeValue,
        mod_amount: Option<f64>,
        mod_offset: Option<f64>,
        mod_via: Option<String>,
    ) {
        let has_mod_meta = mod_amount.is_some() || mod_offset.is_some() || mod_via.is_some();
        if let RuntimeValue::NodeRef(d) = dest
            && self.should_modulate_filter_cutoff_target(src, d, has_mod_meta)
        {
            self.connect_pipe_to_param_target(
                src,
                d,
                PARAM_CUTOFF,
                mod_amount,
                mod_offset,
                mod_via,
            );
            return;
        }
        match (src, dest) {
            (
                RuntimeValue::NodeRef(_) | RuntimeValue::Array(_),
                RuntimeValue::NodeRef(_) | RuntimeValue::Array(_),
            ) => {
                let s_slice = match src {
                    RuntimeValue::Array(arr) => arr.as_slice(),
                    single => core::slice::from_ref(single),
                };
                let d_slice = match dest {
                    RuntimeValue::Array(arr) => arr.as_slice(),
                    single => core::slice::from_ref(single),
                };
                for s in s_slice {
                    if let RuntimeValue::NodeRef(s_id) = s {
                        for d in d_slice {
                            if let RuntimeValue::NodeRef(d_id) = d {
                                self.connect_audio_nodes(s_id, d_id);
                            }
                        }
                    }
                }
            }
            (
                RuntimeValue::ParamTarget {
                    node_id: s_id,
                    param_name: s_port,
                },
                RuntimeValue::NodeRef(d),
            ) => {
                self.connect_param_target_source_to_node(
                    s_id, s_port, d, mod_amount, mod_offset, mod_via,
                );
            }
            (
                _,
                RuntimeValue::ParamTarget {
                    node_id,
                    param_name,
                },
            ) => {
                self.connect_pipe_to_param_target(
                    src, node_id, param_name, mod_amount, mod_offset, mod_via,
                );
            }
            _ => {}
        }
    }

    fn connect_param_target_source_to_node(
        &mut self,
        s_id: &str,
        s_port: &str,
        d: &str,
        mod_amount: Option<f64>,
        mod_offset: Option<f64>,
        mod_via: Option<String>,
    ) {
        let source_port = routing_graph::drum_voice_source_port(s_port)
            .map(str::to_string)
            .or_else(|| Some(s_port.to_string()));
        let tgt_entry = self.resolve_audio_chain_entry(d, s_id);
        let is_non_audio_sink = self
            .nodes
            .get(&tgt_entry)
            .is_some_and(|n| routing_graph::is_non_audio_sink_module(&n.module_type));
        if !is_non_audio_sink && self.explicitly_routed_sources.insert(s_id.to_string()) {
            self.connections.retain(|c| {
                c.source_id != s_id
                    || c.source_port.is_some()
                    || c.is_modulation
                    || c.target_param.is_some()
                    || self
                        .nodes
                        .get(&c.target_id)
                        .is_some_and(|n| routing_graph::is_non_audio_sink_module(&n.module_type))
            });
        }
        self.connections.push(AudioConnection {
            source_id: s_id.to_string(),
            source_port,
            target_id: tgt_entry,
            is_modulation: false,
            target_param: None,
            mod_amount,
            mod_offset,
            mod_via,
        });
    }

    fn connect_pipe_to_param_target(
        &mut self,
        src: &RuntimeValue,
        node_id: &str,
        param_name: &str,
        mod_amount: Option<f64>,
        mod_offset: Option<f64>,
        mod_via: Option<String>,
    ) {
        if routing_graph::is_audio_port(param_name) {
            self.connect_pipe_to_audio_port(
                src, node_id, param_name, mod_amount, mod_offset, mod_via,
            );
            return;
        }

        let (source_id, source_port) = match src {
            RuntimeValue::NodeRef(s) => (s.clone(), None),
            RuntimeValue::ParamTarget {
                node_id: s_id,
                param_name: s_port,
            } => {
                let resolved_port = routing_graph::drum_voice_source_port(s_port)
                    .map(str::to_string)
                    .or_else(|| Some(s_port.clone()));
                (s_id.clone(), resolved_port)
            }
            _ => (
                routing_graph::create_inline_modulator(
                    src,
                    &mut self.nodes,
                    &mut self.inline_counter,
                ),
                None,
            ),
        };
        let target_id = self.resolve_pipe_modulation_target(node_id, param_name);
        let target_canon = self.nodes.get(&target_id).map_or_else(String::new, |n| {
            crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
        });
        let norm_param =
            crate::audio_engine_bridge::modulation_mapping::normalize_modulation_target_param(
                &target_canon,
                param_name,
            );
        self.connections.push(AudioConnection {
            source_id,
            source_port,
            target_id,
            is_modulation: true,
            target_param: Some(norm_param.into_owned()),
            mod_amount,
            mod_offset,
            mod_via,
        });
    }

    fn connect_pipe_to_audio_port(
        &mut self,
        src: &RuntimeValue,
        node_id: &str,
        param_name: &str,
        mod_amount: Option<f64>,
        mod_offset: Option<f64>,
        mod_via: Option<String>,
    ) {
        let is_non_audio_sink = self
            .nodes
            .get(node_id)
            .is_some_and(|n| routing_graph::is_non_audio_sink_module(&n.module_type));
        let (target_param, clear_default) = if param_name == "in" || param_name == "audio_in" {
            (None, !is_non_audio_sink)
        } else if param_name == PARAM_SIDECHAIN
            || param_name == PARAM_SC
            || param_name.starts_with("stem")
            || is_non_audio_sink
        {
            (Some(param_name.to_string()), false)
        } else {
            (Some(param_name.to_string()), true)
        };
        let raw_slice = match src {
            RuntimeValue::Array(arr) => arr.as_slice(),
            single => core::slice::from_ref(single),
        };
        let s_items: Vec<(String, Option<String>)> = raw_slice
            .iter()
            .filter_map(|item| match item {
                RuntimeValue::NodeRef(s) => Some((s.clone(), None)),
                RuntimeValue::ParamTarget {
                    node_id: s_id,
                    param_name: s_port,
                } => Some((
                    s_id.clone(),
                    routing_graph::drum_voice_source_port(s_port)
                        .map(str::to_string)
                        .or_else(|| Some(s_port.clone())),
                )),
                _ => None,
            })
            .collect();
        for (s, s_port) in s_items {
            let s_effective = if s_port.is_none() {
                self.resolve_audio_chain_exit(&s, node_id)
            } else {
                s
            };
            let tgt_id = if target_param.is_none() {
                self.resolve_audio_chain_entry(node_id, &s_effective)
            } else {
                node_id.to_string()
            };
            if clear_default && !self.explicitly_routed_sources.contains(&s_effective) {
                self.explicitly_routed_sources.insert(s_effective.clone());
                self.connections.retain(|c| {
                    c.source_id != s_effective || c.is_modulation || c.target_param.is_some()
                });
            }
            if !self.connections.iter().any(|c| {
                c.source_id == s_effective
                    && c.source_port == s_port
                    && c.target_id == tgt_id
                    && !c.is_modulation
                    && c.target_param == target_param
            }) {
                self.connections.push(AudioConnection {
                    source_id: s_effective,
                    source_port: s_port,
                    target_id: tgt_id,
                    is_modulation: false,
                    target_param: target_param.clone(),
                    mod_amount,
                    mod_offset,
                    mod_via: mod_via.clone(),
                });
            }
        }
    }

    fn resolve_pipe_modulation_target(&mut self, node_id: &str, param_name: &str) -> String {
        let p_low = param_name.trim().to_ascii_lowercase();
        let primary_param = match p_low.as_str() {
            "cutoff" | "cut" | "lpf" => PARAM_CUTOFF,
            "res" | "resonance" => PARAM_RESONANCE,
            "drive" | "drv" => crate::evaluator::constants::PARAM_DRIVE,
            _ => return node_id.to_string(),
        };
        let root_id = routing_graph::find_root_generator(node_id, &self.nodes, &self.connections);
        if node_id != root_id {
            let tail_canon = self.nodes.get(node_id).map_or_else(String::new, |n| {
                crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
            });
            if !tail_canon.is_empty()
                && crate::audio_engine_bridge::resolve_modulation_target_port(
                    &tail_canon,
                    primary_param,
                )
                .is_some()
            {
                return node_id.to_string();
            }
            if primary_param == crate::evaluator::constants::PARAM_DRIVE
                && let Some(promoted) = self.promote_chain_lowpass_to_ladder_for_drive(node_id)
            {
                return promoted;
            }
        }
        let auto_filter_id = format!("{root_id}{AUTO_FILTER_SUFFIX}");
        if self.nodes.contains_key(&auto_filter_id) {
            return root_id;
        }
        let Some((root_mod, root_canon)) = self.nodes.get(&root_id).map(|n| {
            (
                n.module_type.clone(),
                crate::audio_engine_bridge::resolve_canonical_module(&n.module_type),
            )
        }) else {
            return node_id.to_string();
        };
        if routing_graph::is_generator_module(&root_mod)
            && root_canon != crate::types::constants::MODULE_DRUM_MACHINE
            && !root_id.ends_with(AUTO_FILTER_SUFFIX)
            && !self.has_existing_or_immediate_filter(&root_id)
            && (root_canon == crate::types::constants::MODULE_SAMPLER
                || crate::audio_engine_bridge::resolve_modulation_target_port(
                    &root_canon,
                    primary_param,
                )
                .is_none())
        {
            let (cutoff_val, res_val, drive_val) = self.nodes.get(&root_id).map_or_else(
                || Self::extract_auto_filter_params(&super::HashMap::new()),
                |n| Self::extract_auto_filter_params(&n.params),
            );
            self.strip_moved_auto_filter_params(&root_id);
            let _af = self.attach_companion_auto_filter(&root_id, cutoff_val, res_val, drive_val);
            return root_id;
        }
        node_id.to_string()
    }
}

impl Default for Evaluator {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod decl_pipe_unit_tests {
    use crate::compile;

    #[test]
    fn test_pipe_routing_preserves_sidechain_and_audio_connections() {
        let res = compile(
            "kick = Drum(#kick)\nbass = Synth(waveform: #saw)\nsc = Compressor(ratio: 5.0)\nkick > sc.sidechain\nkick > out\nbass > sc > out\nkick.four()\nbass [F1]",
        );
        let g = res.graph.expect("compiled graph");
        assert!(g.connections.iter().any(|c| c.source_id == "kick"
            && c.target_id == "sc"
            && c.target_param.as_deref() == Some("sidechain")));
        assert!(
            g.connections
                .iter()
                .any(|c| c.source_id == "bass" && c.target_id == "sc" && c.target_param.is_none())
        );
    }

    #[test]
    fn test_multi_hop_inline_pipe_does_not_duplicate_nodes() {
        let res = compile(
            "automix: off\nhat = Drum(#hat_closed).hpf(420hz).lpf(8000hz).gain(0.34)\nhat > out\nhat [x x x x]",
        );
        let g = res.graph.expect("compiled graph");
        let hpf_nodes: Vec<&String> = g
            .nodes
            .iter()
            .filter(|(_, n)| n.module_type == "HighPass")
            .map(|(id, _)| id)
            .collect();
        assert_eq!(
            hpf_nodes.len(),
            1,
            "Expected exactly 1 inline HighPass node, got: {hpf_nodes:?}"
        );
        let hpf_id = hpf_nodes[0];
        assert!(
            g.connections
                .iter()
                .any(|c| c.source_id == "hat" && &c.target_id == hpf_id),
            "hat should connect to {hpf_id}"
        );
        assert!(
            !g.connections
                .iter()
                .any(|c| &c.source_id == hpf_id && c.target_id == "out"),
            "{hpf_id} should not bypass downstream inline nodes directly to out"
        );
    }
}
