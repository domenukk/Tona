//! Master limiter ceiling propagation, preset/definition overrides, and preset stage validation.

use crate::evaluator::{
    Environment, Evaluator, Expression, HashMap, RuntimeValue, String, ToString, Vec,
    coerce_freq_param_value,
};

mod auto_filter;
mod companion_filter_env;
mod stage_chain_diag;

use self::stage_chain_diag::{find_matching_synth_def_body, stmts_mention_ident};

/// Temporary parameter key recording inline modulator source IDs bound via `drive:` / `drv:`
/// on `PolySynth` constructors before companion `{track}_filter` attachment.
pub const PARAM_DRIVE_MOD_SOURCES: &str = "__drive_mod_sources";
/// Suffix of synthesized companion filter-envelope nodes (`{track}_fenv`).
pub const AUTO_FILTER_ENV_SUFFIX: &str = "_fenv";

const LIMITER_CEILING_KEY: &str = "limiter_ceiling";
const CEILING_KEY: &str = "ceiling";
const MASTER_BUS_MODULE: &str = "MasterBus";
const ZERO_PROBE_F64: f64 = 0.0;
const DUMMY_LINE: usize = 1;
const DUMMY_COL: usize = 1;

impl Evaluator {
    pub(in crate::evaluator::statements) fn apply_limiter_ceiling_to_master_nodes(
        &mut self,
        ceiling_db: f64,
        overwrite: bool,
    ) {
        let mut found = false;
        for node in self.nodes.values_mut() {
            if node.module_type == MASTER_BUS_MODULE
                || matches!(node.id.as_str(), "out" | "master" | "master_limiter")
            {
                if overwrite {
                    node.params.insert(
                        LIMITER_CEILING_KEY.to_string(),
                        serde_json::Value::from(ceiling_db),
                    );
                    node.params
                        .insert(CEILING_KEY.to_string(), serde_json::Value::from(ceiling_db));
                } else {
                    node.params
                        .entry(LIMITER_CEILING_KEY.to_string())
                        .or_insert_with(|| serde_json::Value::from(ceiling_db));
                    node.params
                        .entry(CEILING_KEY.to_string())
                        .or_insert_with(|| serde_json::Value::from(ceiling_db));
                }
                found = true;
            }
        }
        if !found {
            let params = HashMap::from([
                (
                    LIMITER_CEILING_KEY.to_string(),
                    serde_json::Value::from(ceiling_db),
                ),
                (CEILING_KEY.to_string(), serde_json::Value::from(ceiling_db)),
            ]);
            self.nodes.insert(
                "out".to_string(),
                crate::types::AudioNodeConfig {
                    id: "out".to_string(),
                    module_type: MASTER_BUS_MODULE.to_string(),
                    params,
                },
            );
        }
    }

    pub(crate) fn apply_config_overrides<'a>(
        &mut self,
        root: &str,
        overrides: impl IntoIterator<Item = (&'a str, &'a Expression)>,
        env: &mut Environment,
    ) {
        let mod_type = self
            .nodes
            .get(root)
            .map_or_else(String::new, |n| n.module_type.clone());
        let mut sorted_overrides: Vec<(&'a str, &'a Expression)> = overrides.into_iter().collect();
        sorted_overrides.sort_by_key(|(k, _)| *k);
        for (k, v) in sorted_overrides {
            let val = self.eval_param_value(&mod_type, k, v, env);
            let coerced = coerce_freq_param_value(k, Some(v), val);
            if let Some(node) = self.nodes.get_mut(root) {
                node.params.insert(k.to_string(), coerced.to_json_val());
            }
        }
    }

    pub(crate) fn definition_root_overrides<'a>(
        root_module_type: &'a str,
        formal_params: &'a [(String, Option<Expression>)],
        body: &'a [crate::types::Statement],
        named_args: &'a HashMap<String, Expression>,
    ) -> impl Iterator<Item = (&'a str, &'a Expression)> {
        named_args
            .iter()
            .filter(move |(arg_name, _)| {
                if let Some(formal) =
                    crate::evaluator::strict_diagnostics::resolve_synth_preset_formal_name(
                        formal_params,
                        arg_name,
                    )
                {
                    if stmts_mention_ident(body, formal) {
                        return false;
                    }
                    return !root_module_type.is_empty()
                        && crate::audio_engine_bridge::validate_node_parameters(
                            root_module_type,
                            &HashMap::from([(
                                (*arg_name).clone(),
                                serde_json::Value::from(ZERO_PROBE_F64),
                            )]),
                            DUMMY_LINE,
                            DUMMY_COL,
                        )
                        .is_empty();
                }
                true
            })
            .map(|(arg_name, value)| (arg_name.as_str(), value))
    }

    pub(crate) fn apply_definition_root_overrides_with_body(
        &mut self,
        root: &str,
        formal_params: &[(String, Option<Expression>)],
        body: &[crate::types::Statement],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) {
        let Some(named) = named_args else {
            return;
        };
        let root_mod_type = self
            .nodes
            .get(root)
            .map_or_else(String::new, |n| n.module_type.clone());
        let mut override_map: HashMap<String, Expression> =
            Self::definition_root_overrides(&root_mod_type, formal_params, body, named)
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect();
        if override_map.is_empty() {
            return;
        }
        if self.voice_configs.contains_key(root) {
            if let Some(gain_val) = self.apply_voice_clone_overrides(root, Some(&override_map), env)
                && let Some(vg_id) = self.find_voice_post_gain_node(root)
                && let Some(vg_node) = self.nodes.get_mut(&vg_id)
            {
                vg_node
                    .params
                    .insert(crate::types::constants::PARAM_GAIN.to_string(), gain_val);
            }
            override_map.retain(|k, _| !Self::is_voice_handled_override_key(k));
            if override_map.is_empty() {
                return;
            }
        }
        let chain_tail =
            crate::evaluator::routing_graph::find_chain_tail(root, &self.nodes, &self.connections);
        self.apply_cloned_track_overrides(root, &chain_tail, &override_map, env);
    }

    pub(crate) fn apply_definition_root_overrides(
        &mut self,
        root: &str,
        formal_params: &[(String, Option<Expression>)],
        named_args: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) {
        const MAX_MODULE_SEARCH_DEPTH: usize = 6;
        let body: Vec<crate::types::Statement> =
            find_matching_synth_def_body(formal_params, env, MAX_MODULE_SEARCH_DEPTH)
                .map_or_else(Vec::new, <[crate::types::Statement]>::to_vec);
        self.apply_definition_root_overrides_with_body(root, formal_params, &body, named_args, env);
    }

    pub(crate) fn try_eval_preset_declaration(
        &mut self,
        name: &str,
        module_type: Option<&str>,
        config: Option<&HashMap<String, Expression>>,
        env: &mut Environment,
    ) -> bool {
        let Some(type_name) = module_type else {
            return false;
        };
        if type_name.contains('.') {
            let parts: Vec<&str> = type_name.split('.').collect();
            let mut cur_env = env.clone();
            let mut found = true;
            for part in &parts[..parts.len() - 1] {
                if let Some(RuntimeValue::Module(m_env)) = cur_env.get(part) {
                    cur_env = (**m_env).clone();
                } else {
                    found = false;
                    break;
                }
            }
            if found {
                let mut extra_outer = Vec::new();
                for (k, v) in env.frame_entries() {
                    if !cur_env.contains(k) {
                        extra_outer.push((k.to_string(), v.clone()));
                    }
                }
                for (k, v) in extra_outer {
                    cur_env.set(k, v);
                }
                let preset_name = parts[parts.len() - 1];
                if let Some(RuntimeValue::SynthDefinition {
                    params: formal_params,
                    body,
                    ..
                }) = cur_env.get(preset_name).cloned()
                {
                    let preset_lower = preset_name.to_ascii_lowercase();
                    if let Some(RuntimeValue::NodeRef(root)) = self.try_eval_user_defined(
                        preset_name,
                        &preset_lower,
                        &[],
                        config,
                        &mut cur_env,
                    ) {
                        self.apply_definition_root_overrides_with_body(
                            &root,
                            &formal_params,
                            &body,
                            config,
                            env,
                        );
                        self.bind_generator_result(name, &root, env);
                        return true;
                    }
                }
            }
        }
        let Some(RuntimeValue::SynthDefinition {
            params: formal_params,
            body,
            ..
        }) = env.get(type_name).cloned()
        else {
            return false;
        };
        let type_lower = type_name.to_ascii_lowercase();
        let Some(RuntimeValue::NodeRef(root)) =
            self.try_eval_user_defined(type_name, &type_lower, &[], config, env)
        else {
            return false;
        };
        self.apply_definition_root_overrides_with_body(&root, &formal_params, &body, config, env);
        self.bind_generator_result(name, &root, env);
        true
    }

    pub(crate) const INTERNAL_CLONE_TEMPLATE_MARKER: &str = "__clone_template_source";

    pub(crate) fn mark_track_sequenced(&mut self, target_id: &str) {
        let root_id = crate::evaluator::routing_graph::find_root_generator(
            target_id,
            &self.nodes,
            &self.connections,
        );
        if let Some(root_cfg) = self.nodes.get_mut(&root_id) {
            root_cfg.params.remove(Self::INTERNAL_CLONE_TEMPLATE_MARKER);
        }
    }

    #[must_use]
    fn tail_after_last_counter_segment(s: &str) -> Option<&str> {
        for (idx, _) in s.rmatch_indices('_') {
            let before = &s[..idx];
            if let Some((_, digits)) = before.rsplit_once('_')
                && !digits.is_empty()
                && digits.chars().all(|c| c.is_ascii_digit())
            {
                let tail = &s[idx + 1..];
                if !tail.is_empty() {
                    return Some(tail);
                }
            }
        }
        None
    }

    #[must_use]
    pub(in crate::evaluator::statements) fn extract_cloned_stage_stem(
        next_src: &str,
        root_id: &str,
    ) -> String {
        let without_digits = next_src
            .trim_end_matches(|c: char| c.is_ascii_digit())
            .trim_end_matches('_');
        let root_prefix = alloc::format!("{root_id}_");
        let stripped_root = without_digits.strip_prefix(&root_prefix);
        let stem = stripped_root
            .and_then(|rest| Self::tail_after_last_counter_segment(rest).or(Some(rest)))
            .or_else(|| Self::tail_after_last_counter_segment(without_digits))
            .or_else(|| without_digits.rsplit_once('_').map(|(_, tail)| tail))
            .unwrap_or(without_digits);
        if stem.is_empty() {
            "fx".to_string()
        } else {
            stem.to_string()
        }
    }

    pub(in crate::evaluator::statements) fn prune_idle_clone_template_terminal_wires(&mut self) {
        const MAX_TEMPLATE_CHAIN_HOPS: usize = 32;
        const AUTO_MIXER_NODE_ID: &str = "__automix";
        let is_sink =
            |id: &str| crate::types::constants::is_terminal_node(id) || id == AUTO_MIXER_NODE_ID;
        let mut template_roots = Vec::new();
        for (id, cfg) in &mut self.nodes {
            if cfg
                .params
                .remove(Self::INTERNAL_CLONE_TEMPLATE_MARKER)
                .and_then(|v| v.as_bool())
                == Some(true)
            {
                template_roots.push(id.clone());
            }
        }
        if self.events.is_empty() {
            return;
        }
        for root_id in template_roots {
            if self.voice_configs.contains_key(&root_id) {
                continue;
            }
            let Some(root_cfg) = self.nodes.get(&root_id) else {
                continue;
            };
            let canon = crate::audio_engine_bridge::resolve_canonical_module(&root_cfg.module_type);
            let is_triggered_gen = matches!(
                canon.as_str(),
                "PolySynth"
                    | "Synth"
                    | "DrumMachine"
                    | "Sampler"
                    | "Fm"
                    | "Wavetable"
                    | "Additive"
                    | "KarplusStrong"
                    | "Waveguide"
                    | "ModalSynth"
                    | "PhaseDistortion"
                    | "Granular"
            );
            if !is_triggered_gen {
                continue;
            }
            let mut chain_ids: hashbrown::HashSet<String> =
                hashbrown::HashSet::from([root_id.clone()]);
            let mut cur = root_id;
            for _ in 0..MAX_TEMPLATE_CHAIN_HOPS {
                let next_opt = self
                    .connections
                    .iter()
                    .find(|c| {
                        c.source_id == cur
                            && !c.is_modulation
                            && c.target_param.is_none()
                            && !is_sink(&c.target_id)
                    })
                    .map(|c| c.target_id.clone());
                let Some(next_id) = next_opt else {
                    break;
                };
                let inc_audio = self
                    .connections
                    .iter()
                    .filter(|c| {
                        c.target_id == next_id && !c.is_modulation && c.target_param.is_none()
                    })
                    .count();
                if inc_audio != 1 || !chain_ids.insert(next_id.clone()) {
                    break;
                }
                cur = next_id;
            }
            let has_events = self.events.iter().any(|e| chain_ids.contains(&e.target_id));
            let feeds_other = self.connections.iter().any(|c| {
                chain_ids.contains(&c.source_id)
                    && !chain_ids.contains(&c.target_id)
                    && !(is_sink(&c.target_id) && !c.is_modulation && c.target_param.is_none())
            });
            if !has_events && !feeds_other {
                self.connections.retain(|c| {
                    !(c.source_id == cur
                        && is_sink(&c.target_id)
                        && !c.is_modulation
                        && c.target_param.is_none())
                });
            }
        }
    }

    pub(in crate::evaluator::statements) fn clone_track_modulation_connections(
        &mut self,
        old_to_new: &HashMap<String, String>,
    ) {
        let mut fenv_map: HashMap<String, String> = HashMap::new();
        for (old_id, new_id) in old_to_new {
            let old_fenv = alloc::format!("{old_id}{AUTO_FILTER_ENV_SUFFIX}");
            if let Some(mut fenv_cfg) = self.nodes.get(&old_fenv).cloned() {
                let new_fenv = alloc::format!("{new_id}{AUTO_FILTER_ENV_SUFFIX}");
                fenv_cfg.id.clone_from(&new_fenv);
                self.nodes.insert(new_fenv.clone(), fenv_cfg);
                self.explicitly_routed_sources.insert(new_fenv.clone());
                fenv_map.insert(old_fenv, new_fenv);
            }
        }
        let mut cloned_mod_conns = Vec::new();
        for conn in &self.connections {
            let is_secondary_audio = !conn.is_modulation
                && matches!(
                    conn.target_param.as_deref(),
                    Some("carrier" | "sidechain" | "sc" | "modulator")
                );
            if (conn.is_modulation || is_secondary_audio)
                && let Some(new_target) = old_to_new.get(&conn.target_id)
            {
                let mut cloned = conn.clone();
                if let Some(new_src) = fenv_map.get(&cloned.source_id) {
                    cloned.source_id.clone_from(new_src);
                }
                cloned.target_id.clone_from(new_target);
                cloned_mod_conns.push(cloned);
            }
        }
        self.connections.extend(cloned_mod_conns);
    }

    #[must_use]
    const fn modulation_param_alias_group(p: &str) -> Option<&'static str> {
        if p.eq_ignore_ascii_case("cutoff")
            || p.eq_ignore_ascii_case("cut")
            || p.eq_ignore_ascii_case("lpf")
        {
            Some(crate::types::constants::PARAM_CUTOFF)
        } else if p.eq_ignore_ascii_case("resonance")
            || p.eq_ignore_ascii_case("res")
            || p.eq_ignore_ascii_case("q")
        {
            Some(crate::types::constants::PARAM_RESONANCE)
        } else if p.eq_ignore_ascii_case("drive") || p.eq_ignore_ascii_case("drv") {
            Some(crate::evaluator::constants::PARAM_DRIVE)
        } else if p.eq_ignore_ascii_case("width") || p.eq_ignore_ascii_case("wid") {
            Some("width")
        } else {
            None
        }
    }

    pub(super) fn clear_target_param_modulation(
        &mut self,
        target_id: &str,
        raw_param: &str,
        resolved_param: &str,
    ) {
        let auto_filter_id = alloc::format!("{target_id}{}", crate::evaluator::AUTO_FILTER_SUFFIX);
        let group = Self::modulation_param_alias_group(raw_param)
            .or_else(|| Self::modulation_param_alias_group(resolved_param));
        self.connections.retain(|conn| {
            let matches_target = conn.target_id == target_id
                || (group.is_some() && conn.target_id == auto_filter_id);
            if !conn.is_modulation || !matches_target {
                return true;
            }
            let Some(ref tgt_p) = conn.target_param else {
                return true;
            };
            let same_group = group.is_some() && Self::modulation_param_alias_group(tgt_p) == group;
            !(same_group
                || tgt_p.eq_ignore_ascii_case(raw_param)
                || tgt_p.eq_ignore_ascii_case(resolved_param))
        });
    }

    #[must_use]
    pub(super) fn is_override_modulator_value(&self, param_key: &str, val: &RuntimeValue) -> bool {
        if matches!(
            param_key.to_ascii_lowercase().as_str(),
            "sample" | "in" | "source" | "sidechain" | "carrier" | "modulator"
        ) {
            return false;
        }
        match val {
            RuntimeValue::NodeRef(id) => self.nodes.get(id).is_some_and(|n| {
                crate::audio_engine_bridge::is_control_or_utility_module(&n.module_type)
            }),
            RuntimeValue::ParamTarget { .. } => true,
            RuntimeValue::Object(map) => {
                map.contains_key("rate") || map.contains_key("attack") || map.contains_key("shape")
            }
            _ => false,
        }
    }

    pub(super) fn eval_override_param_with_modulation(
        &mut self,
        canonical_mod: &str,
        target_node_id: &str,
        param_key: &str,
        resolved_key: &str,
        expr: &Expression,
        env: &mut Environment,
    ) -> RuntimeValue {
        const UNITY_MOD_AMOUNT: f64 = 1.0;
        const FALLBACK_DEFAULT_SI: f64 = 0.0;

        self.clear_target_param_modulation(target_node_id, param_key, resolved_key);
        let val = self.eval_node_param_with_inline_modulation(
            canonical_mod,
            target_node_id,
            param_key,
            expr,
            env,
        );
        if self.is_override_modulator_value(param_key, &val) {
            let mod_id = match &val {
                RuntimeValue::NodeRef(id) => id.clone(),
                RuntimeValue::ParamTarget { node_id, .. } => node_id.clone(),
                _ => crate::evaluator::routing_graph::create_inline_modulator(
                    &val,
                    &mut self.nodes,
                    &mut self.inline_counter,
                ),
            };
            let canonical_param = match param_key.to_ascii_lowercase().as_str() {
                "cut" | "lpf" => crate::types::constants::PARAM_CUTOFF.to_string(),
                "res" | "q" => crate::types::constants::PARAM_RESONANCE.to_string(),
                "drv" => crate::evaluator::constants::PARAM_DRIVE.to_string(),
                _ => resolved_key.to_string(),
            };
            self.connections.push(crate::types::AudioConnection {
                source_id: mod_id,
                source_port: None,
                target_id: target_node_id.to_string(),
                is_modulation: true,
                target_param: Some(canonical_param.clone()),
                mod_amount: Some(UNITY_MOD_AMOUNT),
                mod_offset: None,
                mod_via: None,
            });
            let default_si = crate::audio_engine_bridge::module_registry()
                .get_parameter_definition(canonical_mod, &canonical_param)
                .map_or(FALLBACK_DEFAULT_SI, |def| {
                    let d = f64::from(def.default);
                    if def.unit_kind() == audio_engine::graph::ParamUnit::Milliseconds {
                        d / f64::from(audio_engine::graph::ParamUnit::MILLISECONDS_PER_SECOND)
                    } else {
                        d
                    }
                });
            return RuntimeValue::Number(default_si);
        }
        if let Some(num) = crate::evaluator::routing_graph::resolve_section_symbolic_enum_param(
            canonical_mod,
            param_key,
            &val,
        ) {
            RuntimeValue::Number(num)
        } else {
            val
        }
    }

    pub(crate) fn validate_track_clone_overrides_diag(
        &mut self,
        callee: &str,
        n_args: &HashMap<String, Expression>,
        env: &Environment,
    ) {
        let Some(RuntimeValue::NodeRef(tail_id)) = env.get(callee) else {
            return;
        };
        let root_id = crate::evaluator::routing_graph::find_root_generator(
            tail_id,
            &self.nodes,
            &self.connections,
        );
        let root_mod = if self.voice_configs.contains_key(&root_id)
            || self.voice_configs.contains_key(callee)
        {
            "Voice".to_string()
        } else if let Some(cfg) = self.nodes.get(&root_id) {
            cfg.module_type.clone()
        } else {
            return;
        };
        let root_canon = Self::resolve_canonical_module_in_env(&root_mod, env);
        let mut root_args = HashMap::new();
        for (pn, pe) in n_args {
            if root_canon == crate::types::constants::MODULE_SAMPLER
                && matches!(pn.to_ascii_lowercase().as_str(), "from" | "offset")
            {
                continue;
            }
            let is_drum_pad = root_canon == crate::types::constants::MODULE_DRUM_MACHINE
                && pn
                    .split_once('.')
                    .is_some_and(|(pad, _)| crate::theory::drum_voice_note(pad).is_some());
            if !pn.contains('.') || is_drum_pad {
                root_args.insert(pn.clone(), pe.clone());
            } else {
                let dotted = alloc::format!("{callee}.{pn}");
                self.validate_param_target_path(&dotted, pe.location(), env, "track copy override");
                self.validate_member_assignment_unit_and_range_opts(&dotted, pe, env, true);
                self.validate_member_assignment_tag_value(&dotted, pe, env);
            }
        }
        if !root_args.is_empty() {
            let is_fx_only_chain = !self.voice_configs.contains_key(&root_id)
                && !self.voice_configs.contains_key(callee)
                && self.nodes.get(&root_id).is_some_and(|cfg| {
                    !crate::evaluator::routing_graph::is_generator_module(&cfg.module_type)
                        && !cfg.params.contains_key("bus_members")
                });
            let fx_stages = if is_fx_only_chain {
                self.collect_fx_chain_stage_ids(tail_id)
            } else {
                Vec::new()
            };
            self.validate_clone_root_args_diag(
                (&root_id, tail_id),
                (&root_mod, &root_canon),
                &root_args,
                &fx_stages,
                env,
            );
        }
    }

    #[must_use]
    pub(super) fn collect_downstream_inline_stages(
        &self,
        root_id: &str,
        tail_id: &str,
    ) -> Vec<String> {
        const MAX_DOWNSTREAM_CHAIN_HOPS: usize = 32;
        if tail_id == root_id {
            return Vec::new();
        }
        let auto_filter_id = alloc::format!("{root_id}{}", crate::evaluator::AUTO_FILTER_SUFFIX);
        let mut rev = Vec::new();
        let mut cur = tail_id.to_string();
        for _ in 0..MAX_DOWNSTREAM_CHAIN_HOPS {
            if cur == root_id {
                break;
            }
            if cur != auto_filter_id
                && !cur.contains(
                    crate::evaluator::expressions::voice_and_resample::VOICE_POST_GAIN_TAG,
                )
                && self.nodes.contains_key(&cur)
            {
                rev.push(cur.clone());
            }
            let prev_opt = self
                .connections
                .iter()
                .find(|c| {
                    c.target_id == cur
                        && !c.is_modulation
                        && c.target_param.is_none()
                        && c.source_port.is_none()
                        && !c.source_id.contains("_send_")
                        && !c.source_id.ends_with("_strip")
                })
                .map(|c| c.source_id.clone());
            match prev_opt {
                Some(src) => cur = src,
                None => break,
            }
        }
        rev.reverse();
        rev
    }

    #[must_use]
    pub(super) fn find_any_chain_filter_stage(
        &self,
        dst_root: &str,
        chain_tail: &str,
    ) -> Option<String> {
        const MAX_FILTER_CHAIN_HOPS: usize = 32;
        let mut cur = chain_tail.to_string();
        for _ in 0..MAX_FILTER_CHAIN_HOPS {
            if cur == dst_root {
                break;
            }
            if self.nodes.get(&cur).is_some_and(|node| {
                let canon = crate::audio_engine_bridge::resolve_canonical_module(&node.module_type);
                matches!(
                    canon.as_str(),
                    "LowPass"
                        | "HighPass"
                        | "BandPass"
                        | "Notch"
                        | "LadderFilter"
                        | "ZdfFilter"
                        | "SallenKey"
                        | "DjFilter"
                        | "AutoFilter"
                        | "StateVariableFilter"
                        | "BiquadFilter"
                )
            }) {
                return Some(cur);
            }
            let prev_opt = self
                .connections
                .iter()
                .find(|c| c.target_id == cur && !c.is_modulation && c.target_param.is_none())
                .map(|c| c.source_id.clone());
            match prev_opt {
                Some(src) => cur = src,
                None => break,
            }
        }
        None
    }

    #[must_use]
    pub(super) fn find_chain_filter_stage(
        &self,
        dst_root: &str,
        chain_tail: &str,
        want_highpass: bool,
    ) -> Option<String> {
        const MAX_FILTER_CHAIN_HOPS: usize = 32;
        let pred: fn(&crate::types::AudioNodeConfig) -> bool = if want_highpass {
            Self::is_highpass_filter_stage_node
        } else {
            Self::is_lowpass_filter_stage_node
        };
        let mut cur = chain_tail.to_string();
        for _ in 0..MAX_FILTER_CHAIN_HOPS {
            if cur == dst_root {
                break;
            }
            if self.nodes.get(&cur).is_some_and(pred) {
                return Some(cur);
            }
            let prev_opt = self
                .connections
                .iter()
                .find(|c| c.target_id == cur && !c.is_modulation && c.target_param.is_none())
                .map(|c| c.source_id.clone());
            match prev_opt {
                Some(src) => cur = src,
                None => break,
            }
        }
        None
    }

    pub(super) fn apply_cloned_hpf_override(
        &mut self,
        dst_root: &str,
        chain_tail: &str,
        k: &str,
        v: &Expression,
        env: &mut Environment,
    ) {
        const HPF_SUFFIX: &str = "_hpf";
        let hpf_id =
            if let Some(existing) = self.find_chain_filter_stage(dst_root, chain_tail, true) {
                existing
            } else {
                let companion_id = alloc::format!("{dst_root}{HPF_SUFFIX}");
                if !self.nodes.contains_key(&companion_id) {
                    let hpf_mod = crate::types::constants::MODULE_HIGH_PASS;
                    self.nodes.insert(
                        companion_id.clone(),
                        crate::types::AudioNodeConfig {
                            id: companion_id.clone(),
                            module_type: hpf_mod.to_string(),
                            params: HashMap::new(),
                        },
                    );
                    let gen_canon = self.nodes.get(dst_root).map_or_else(String::new, |n| {
                        crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
                    });
                    self.splice_auto_filter_connections(
                        dst_root,
                        &companion_id,
                        &gen_canon,
                        Vec::new(),
                    );
                }
                companion_id
            };
        self.apply_cloned_stage_node_override(
            &hpf_id,
            crate::types::constants::PARAM_CUTOFF,
            v,
            env,
        );
        if let Some(root_node) = self.nodes.get_mut(dst_root) {
            root_node.params.remove(k);
        }
    }

    pub(super) fn try_apply_cloned_filter_type_override(
        &mut self,
        dst_root: &str,
        chain_tail: &str,
        k: &str,
        v: &Expression,
        env: &mut Environment,
    ) -> bool {
        if self.node_declares_param(dst_root, crate::types::constants::PARAM_FILTER_TYPE) {
            return false;
        }
        let auto_filter_id = alloc::format!("{dst_root}{}", crate::evaluator::AUTO_FILTER_SUFFIX);
        let stage_id = if self.nodes.contains_key(&auto_filter_id) {
            auto_filter_id
        } else if let Some(inline_lp) = self.find_chain_filter_stage(dst_root, chain_tail, false) {
            inline_lp
        } else {
            return false;
        };
        let tag_str = self.eval_expression(v, env).as_str();
        let Some(cur_mod) = self
            .nodes
            .get(&stage_id)
            .map(|n| crate::audio_engine_bridge::resolve_canonical_module(&n.module_type))
        else {
            return false;
        };
        if let Some((target_mod, fid)) =
            crate::audio_engine_bridge::resolve_filter_topology_with_family(
                &cur_mod,
                crate::audio_engine_bridge::FilterResponseFamily::LowPass,
                &tag_str,
            )
            && let Some(node) = self.nodes.get_mut(&stage_id)
        {
            node.module_type = target_mod.to_string();
            node.params.insert(
                crate::types::constants::PARAM_FILTER_TYPE.to_string(),
                serde_json::Value::from(fid),
            );
        }
        if let Some(root_node) = self.nodes.get_mut(dst_root) {
            root_node.params.remove(k);
        }
        true
    }

    #[must_use]
    pub(super) fn is_bare_synth_envelope_key(k: &str) -> bool {
        matches!(
            k.trim().to_ascii_lowercase().as_str(),
            "attack" | "decay" | "sustain" | "release"
        )
    }

    #[must_use]
    pub(super) fn resolve_downstream_bare_override_stage(
        &self,
        root_id: &str,
        tail_id: &str,
        root_mod: &str,
        root_canon: &str,
        k: &str,
        env: &Environment,
    ) -> Option<String> {
        if tail_id == root_id || k.contains('.') {
            return None;
        }
        if matches!(
            k.trim().to_ascii_lowercase().as_str(),
            "width" | "wid" | "stereo" | "imager"
        ) && let Some(imager_id) = self.find_device_in_chain(tail_id, "stereo_imager")
            && imager_id != root_id
        {
            return Some(imager_id);
        }
        let downstream = self.collect_downstream_inline_stages(root_id, tail_id);
        let reg = crate::audio_engine_bridge::module_registry();
        if matches!(k.trim().to_ascii_lowercase().as_str(), "drive" | "drv")
            && !reg
                .get_valid_parameters(root_canon)
                .iter()
                .any(|p| p == crate::evaluator::constants::PARAM_DRIVE)
            && let Some(drive_stage_id) = downstream.iter().rev().find(|sid| {
                self.nodes.get(*sid).is_some_and(|n| {
                    let st_canon =
                        crate::audio_engine_bridge::resolve_canonical_module(&n.module_type);
                    reg.get_valid_parameters(&st_canon)
                        .iter()
                        .any(|p| p == crate::evaluator::constants::PARAM_DRIVE)
                })
            })
        {
            return Some(drive_stage_id.clone());
        }
        if Self::map_auto_filter_override_key(k).is_some()
            || k.trim().eq_ignore_ascii_case("hpf")
            || Self::is_companion_filter_env_key(k)
            || Self::is_bare_synth_envelope_key(k)
            || self.node_declares_param(root_id, k)
            || Self::is_valid_param_in_env(root_mod, k, env)
            || Self::is_valid_param(root_canon, k)
        {
            return None;
        }
        self.select_fx_chain_bare_override_stage(&downstream, k, env)
            .cloned()
    }

    pub(super) fn validate_single_clone_stage_arg_diag(
        &mut self,
        matched_mod: &str,
        pn: &str,
        pe: &Expression,
        env: &Environment,
    ) {
        let raw_canon = Self::resolve_canonical_module_in_env(matched_mod, env);
        let is_promoted_filter_drive =
            matches!(
                raw_canon.as_str(),
                crate::types::constants::MODULE_LOW_PASS
                    | crate::types::constants::MODULE_HIGH_PASS
            ) && matches!(pn.trim().to_ascii_lowercase().as_str(), "drv" | "drive");
        let eff_mod = if is_promoted_filter_drive {
            crate::types::constants::MODULE_LADDER_FILTER
        } else {
            matched_mod
        };
        let eff_canon = if is_promoted_filter_drive {
            crate::types::constants::MODULE_LADDER_FILTER
        } else {
            raw_canon.as_str()
        };
        let single = HashMap::from([(pn.to_string(), pe.clone())]);
        self.validate_module_named_args(eff_mod, &single, env);
        self.validate_single_param_unit_and_range_opts_in_env(
            eff_mod,
            eff_canon,
            pn,
            pe,
            true,
            Some(env),
        );
        self.validate_single_named_tag_arg(eff_mod, eff_canon, pn, pe);
    }

    fn validate_clone_root_args_diag(
        &mut self,
        (root_id, tail_id): (&str, &str),
        (root_mod, root_canon): (&str, &str),
        root_args: &HashMap<String, Expression>,
        fx_stages: &[String],
        env: &Environment,
    ) {
        if fx_stages.len() > 1 {
            for (pn, pe) in root_args {
                let matched_mod = self
                    .select_fx_chain_bare_override_stage(fx_stages, pn, env)
                    .and_then(|sid| self.nodes.get(sid))
                    .map_or_else(|| root_mod.to_string(), |n| n.module_type.clone());
                self.validate_single_clone_stage_arg_diag(&matched_mod, pn, pe, env);
            }
            return;
        }
        let mut pure_root_args = HashMap::new();
        for (pn, pe) in root_args {
            if let Some(stage_mod) = self
                .resolve_downstream_bare_override_stage(
                    root_id, tail_id, root_mod, root_canon, pn, env,
                )
                .and_then(|sid| self.nodes.get(&sid))
                .map(|n| n.module_type.clone())
            {
                self.validate_single_clone_stage_arg_diag(&stage_mod, pn, pe, env);
            } else {
                pure_root_args.insert(pn.clone(), pe.clone());
            }
        }
        if pure_root_args.is_empty() {
            return;
        }
        self.validate_module_named_args(root_mod, &pure_root_args, env);
        for (pn, pe) in &pure_root_args {
            let is_promoted_filter_drive =
                matches!(
                    root_canon,
                    crate::types::constants::MODULE_LOW_PASS
                        | crate::types::constants::MODULE_HIGH_PASS
                ) && matches!(pn.trim().to_ascii_lowercase().as_str(), "drv" | "drive");
            let eff_mod = if is_promoted_filter_drive {
                crate::types::constants::MODULE_LADDER_FILTER
            } else {
                root_mod
            };
            let eff_canon = if is_promoted_filter_drive {
                crate::types::constants::MODULE_LADDER_FILTER
            } else {
                root_canon
            };
            self.validate_single_param_unit_and_range_opts_in_env(
                eff_mod,
                eff_canon,
                pn,
                pe,
                true,
                Some(env),
            );
            self.validate_single_named_tag_arg(root_mod, root_canon, pn, pe);
        }
    }

    #[must_use]
    pub(crate) fn innermost_method_call(
        expr: &Expression,
    ) -> Option<(&Expression, &str, &[Expression])> {
        let mut cur = expr;
        let mut found = None;
        while let Expression::MethodCall {
            object,
            method,
            args,
            ..
        } = cur
        {
            if method == crate::parser::CALL_INVOKE_METHOD {
                return None;
            }
            found = Some((object.as_ref(), method.as_str(), args.as_slice()));
            cur = object.as_ref();
        }
        found
    }

    pub(crate) fn validate_callable_invoke_chain_args(
        &mut self,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
        env: &Environment,
    ) {
        for arg in args {
            self.validate_chain_calls_in_expr(arg, env);
        }
        if let Some(named) = named_args {
            for val in named.values() {
                self.validate_chain_calls_in_expr(val, env);
            }
        }
    }

    #[must_use]
    pub(super) fn expr_requests_hz_sampler_filter(expr: &Expression, env: &Environment) -> bool {
        match expr {
            Expression::NumberLiteral { value, unit, .. } => {
                unit.as_deref()
                    .is_some_and(|u| u.eq_ignore_ascii_case("hz") || u.eq_ignore_ascii_case("khz"))
                    || *value > 1.0
            }
            Expression::MemberAccess { property, .. } => {
                property.eq_ignore_ascii_case("hz") || property.eq_ignore_ascii_case("khz")
            }
            Expression::NoteLiteral { .. }
            | Expression::BinaryExpression { .. }
            | Expression::FunctionCall { .. }
            | Expression::MethodCall { .. } => true,
            Expression::Identifier { name, .. } => env
                .peek_without_read(name.as_str())
                .is_some_and(|rv| !matches!(rv, RuntimeValue::Number(v) if *v <= 1.0)),
            _ => false,
        }
    }
}

#[cfg(test)]
mod stmt_unit_tests {
    use crate::compile;

    #[test]
    fn test_global_settings_and_module_import_evaluation() {
        let res = compile(
            "bpm: 138\nroot: F1\nscale: phrygian\nmodule Techno {\n    preset Sub = Sine(cutoff: 90hz)\n}\nuse Techno\ns = Sub()\ns [F1]",
        );
        let g = res.graph.expect("compiled graph");
        assert!((g.bpm - 138.0).abs() < 1e-6);
        assert_eq!(g.root, "F1");
        assert_eq!(g.scale, "phrygian");
        assert!(g.nodes.contains_key("s"));
    }

    #[test]
    fn test_m12_1_limiter_ceiling_global_setting_applies_to_master_bus() {
        for (decl, expected) in [
            ("limiter_ceiling = -1.5db", -1.5),
            ("limiter_ceiling: -1.0db", -1.0),
        ] {
            let src = alloc::format!(
                "bpm: 128\n{decl}\nmaster = MasterBus(style: #club)\nsub = Sine(cutoff: 90hz)\n#intro 4bars {{\n    sub [C2 _ C2 _]\n}}\n"
            );
            let g = compile(&src).graph.expect("compiled graph");
            let master = g
                .nodes
                .get("out")
                .or_else(|| g.nodes.get("master"))
                .expect("master node");
            let ceiling = master.params["limiter_ceiling"]
                .as_f64()
                .expect("limiter_ceiling");
            assert!((ceiling - expected).abs() < 1e-6);
        }
    }
}
