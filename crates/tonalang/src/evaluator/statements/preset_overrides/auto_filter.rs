//! Cloned-track parameter overrides, secondary audio re-wiring, and companion `{track}_filter`
//! splicing and modulation mirroring (`R40-F01`, `R41-F01`).

use crate::evaluator::{
    Environment, Evaluator, Expression, HashMap, RuntimeValue, String, ToString, Vec,
    coerce_freq_param_value,
};

const UNITY_LADDER_DRIVE: f64 = 1.0;
const ZERO_DRIVE: f64 = 0.0;
const ZERO_CUTOFF_HZ: f64 = 0.0;

impl Evaluator {
    /// Canonical fallback cutoff (Hz) for auto-attached companion `{track}_filter` stages.
    pub(crate) const DEFAULT_AUTO_FILTER_CUTOFF_HZ: f64 = 1_200.0;
    /// Canonical fallback resonance (`0.0`, flat/un-ringing) for auto-attached `{track}_filter` stages.
    pub(crate) const DEFAULT_AUTO_FILTER_RES: f64 = 0.0;

    fn promote_filter_stage_for_drive(&mut self, node_id: &str) {
        const FILTER_ID_HP24: f32 = 1.0;
        const KEY_FILTER_TYPE: &str = "filter_type";
        let Some(canon) = self
            .nodes
            .get(node_id)
            .map(|n| crate::audio_engine_bridge::resolve_canonical_module(&n.module_type))
        else {
            return;
        };
        let is_hp = canon == crate::types::constants::MODULE_HIGH_PASS;
        if canon != crate::types::constants::MODULE_LOW_PASS && !is_hp {
            return;
        }
        if let Some(node) = self.nodes.get_mut(node_id) {
            node.module_type = crate::types::constants::MODULE_LADDER_FILTER.to_string();
            if is_hp {
                node.params
                    .entry(KEY_FILTER_TYPE.to_string())
                    .or_insert_with(|| serde_json::Value::from(FILTER_ID_HP24));
            }
            node.params
                .entry(crate::evaluator::constants::PARAM_DRIVE.to_string())
                .or_insert_with(|| serde_json::Value::from(ZERO_DRIVE));
            if let Some(q_val) = node.params.remove("q")
                && !node
                    .params
                    .contains_key(crate::types::constants::PARAM_RESONANCE)
                && !node.params.contains_key(crate::types::constants::PARAM_RES)
            {
                node.params
                    .insert(crate::types::constants::PARAM_RESONANCE.to_string(), q_val);
            }
        }
    }

    #[must_use]
    fn resolve_override_param_key(canonical_mod: &str, raw_key: &str) -> String {
        let mut resolved =
            crate::audio_engine_bridge::resolve_parameter_name(canonical_mod, raw_key);
        if resolved.eq_ignore_ascii_case("drv")
            && crate::evaluator::routing_graph::module_exposes_port(
                canonical_mod,
                crate::evaluator::constants::PARAM_DRIVE,
            )
        {
            resolved = crate::evaluator::constants::PARAM_DRIVE.to_string();
        } else if resolved.eq_ignore_ascii_case("q") {
            if canonical_mod == crate::types::constants::MODULE_LADDER_FILTER {
                resolved = crate::types::constants::PARAM_RES.to_string();
            } else if matches!(
                canonical_mod,
                "ZdfFilter"
                    | crate::types::constants::MODULE_LOW_PASS
                    | crate::types::constants::MODULE_HIGH_PASS
            ) {
                resolved = crate::types::constants::PARAM_RESONANCE.to_string();
            }
        } else if resolved.eq_ignore_ascii_case("wid")
            && crate::evaluator::routing_graph::module_exposes_port(canonical_mod, "width")
        {
            resolved = String::from("width");
        }
        resolved
    }

    fn clear_module_specific_param_aliases(
        canonical_mod: &str,
        r_low: &str,
        k_low: &str,
        explicit_cfg_keys: Option<&HashMap<String, Expression>>,
        params: &mut HashMap<String, serde_json::Value>,
    ) {
        let in_group = |grp: &[&str]| grp.contains(&r_low) || grp.contains(&k_low);
        if canonical_mod == "Waveguide" {
            if in_group(&["fb", "feedback", "decay"]) {
                for a in ["fb", "feedback", "decay"] {
                    params.remove(a);
                }
            } else if in_group(&["tone", "brightness"]) {
                for a in ["tone", "brightness"] {
                    params.remove(a);
                }
            }
        } else if canonical_mod == "ModalSynth"
            && in_group(&["damp", "damping", "decay", "release"])
        {
            for a in ["damp", "damping", "decay", "release"] {
                params.remove(a);
            }
        } else if canonical_mod == crate::types::constants::MODULE_FM {
            let algo_num = params
                .get("algo")
                .or_else(|| params.get("algorithm"))
                .and_then(|v| {
                    v.as_f64().or_else(|| {
                        v.as_str()
                            .and_then(|s| {
                                crate::audio_engine_bridge::instrument_params::resolve_registry_enum_tag(
                                    canonical_mod,
                                    "algo",
                                    s,
                                )
                            })
                            .map(f64::from)
                    })
                })
                .unwrap_or(ZERO_DRIVE);
            let algo_idx = (libm::round(algo_num).clamp(ZERO_DRIVE, 7.0) as usize)
                .min(audio_engine::modules::fm::FM_CARRIERS.len() - 1);
            let carriers = audio_engine::modules::fm::FM_CARRIERS[algo_idx];
            let has_non_carrier = carriers.iter().any(|&c| !c);
            if matches!(r_low, "attack" | "decay" | "sustain" | "release") {
                for (op_idx, &is_carrier) in carriers.iter().enumerate() {
                    let op_key = alloc::format!("op{}_{r_low}", op_idx + 1);
                    if is_carrier
                        && !explicit_cfg_keys
                            .is_some_and(|m| m.keys().any(|ck| ck.eq_ignore_ascii_case(&op_key)))
                    {
                        params.remove(&op_key);
                    }
                }
            } else if let Some(suffix) = r_low.strip_prefix("filter_")
                && matches!(suffix, "attack" | "decay" | "sustain" | "release")
            {
                for (op_idx, &is_carrier) in carriers.iter().enumerate() {
                    let op_key = alloc::format!("op{}_{suffix}", op_idx + 1);
                    if (!is_carrier || (!has_non_carrier && op_idx > 0))
                        && !explicit_cfg_keys
                            .is_some_and(|m| m.keys().any(|ck| ck.eq_ignore_ascii_case(&op_key)))
                    {
                        params.remove(&op_key);
                    }
                }
            }
        }
    }

    fn clear_competing_param_aliases(
        canonical_mod: &str,
        raw_key: &str,
        resolved_k: &str,
        explicit_cfg_keys: Option<&HashMap<String, Expression>>,
        params: &mut HashMap<String, serde_json::Value>,
    ) {
        params.remove(raw_key);
        params.remove(resolved_k);
        let r_low = raw_key.trim().to_ascii_lowercase();
        let k_low = resolved_k.trim().to_ascii_lowercase();
        Self::clear_module_specific_param_aliases(
            canonical_mod,
            &r_low,
            &k_low,
            explicit_cfg_keys,
            params,
        );
        let in_group =
            |grp: &[&str]| grp.contains(&r_low.as_str()) || grp.contains(&k_low.as_str());
        if in_group(&["drv", "drive"]) {
            for a in ["drv", "drive"] {
                params.remove(a);
            }
            if canonical_mod == crate::types::constants::MODULE_POLY_SYNTH {
                params.remove("timbre");
            }
        } else if in_group(&["res", "resonance", "q"]) {
            for a in ["res", "resonance", "q"] {
                params.remove(a);
            }
        } else if in_group(&["cutoff", "cut", "freq", "frequency", "lpf"]) {
            for a in ["cutoff", "cut", "freq", "frequency", "lpf"] {
                params.remove(a);
            }
        } else if canonical_mod == crate::types::constants::MODULE_REVERB
            && in_group(&["room", "room_size", "decay", "rt60", "decay_time"])
        {
            for a in ["room", "room_size", "decay", "rt60", "decay_time"] {
                params.remove(a);
            }
        } else if canonical_mod == "Spring" && in_group(&["room", "room_size", "decay"]) {
            for a in ["room", "room_size", "decay"] {
                params.remove(a);
            }
        } else if in_group(&["damp", "damping"]) {
            for a in ["damp", "damping"] {
                params.remove(a);
            }
        } else if in_group(&["thresh", "threshold"]) {
            for a in ["thresh", "threshold"] {
                params.remove(a);
            }
        } else if in_group(&["mix", "wet"]) {
            for a in ["mix", "wet"] {
                params.remove(a);
            }
        } else if in_group(&["fb", "feedback"]) {
            for a in ["fb", "feedback"] {
                params.remove(a);
            }
        } else if in_group(&["gain", "vol", "volume", "level"]) {
            for a in ["gain", "vol", "volume", "level"] {
                params.remove(a);
            }
        } else if canonical_mod == crate::types::constants::MODULE_POLY_SYNTH
            && in_group(&["timbre", "pw", "pulse_width", "width", "pwm"])
        {
            for a in ["timbre", "pw", "pulse_width", "width", "pwm"] {
                params.remove(a);
            }
        } else if matches!(
            canonical_mod,
            crate::types::constants::MODULE_SYNTH | crate::types::constants::MODULE_OSCILLATOR
        ) && in_group(&["pwm", "pw", "pulse_width", "width"])
        {
            for a in ["pwm", "pw", "pulse_width", "width"] {
                params.remove(a);
            }
        } else if !matches!(
            canonical_mod,
            crate::types::constants::MODULE_POLY_SYNTH
                | crate::types::constants::MODULE_SYNTH
                | crate::types::constants::MODULE_OSCILLATOR
        ) && in_group(&["width", "wid", "stereo"])
        {
            for a in ["width", "wid", "stereo"] {
                params.remove(a);
            }
        }
    }

    pub(in crate::evaluator::statements) fn apply_cloned_track_overrides(
        &mut self,
        dst_root: &str,
        chain_tail: &str,
        cfg: &HashMap<String, Expression>,
        env: &mut Environment,
    ) {
        if cfg.keys().any(|k| {
            !k.contains('.') && matches!(k.trim().to_ascii_lowercase().as_str(), "drv" | "drive")
        }) {
            self.promote_filter_stage_for_drive(dst_root);
        }
        let root_mod = self
            .nodes
            .get(dst_root)
            .map_or_else(String::new, |n| n.module_type.clone());
        let root_canon = crate::audio_engine_bridge::resolve_canonical_module(&root_mod);
        let mut sorted: Vec<(&str, &Expression)> =
            cfg.iter().map(|(k, v)| (k.as_str(), v)).collect();
        sorted.sort_by_key(|(k, _)| *k);

        let has_inline_lowpass = self
            .find_chain_filter_stage(dst_root, chain_tail, false)
            .is_some();
        let suppress_auto_filter = if matches!(
            root_canon.as_str(),
            crate::types::constants::MODULE_SAMPLER | crate::types::constants::MODULE_AUDIO_CLIP
        ) {
            has_inline_lowpass
                || self
                    .find_any_chain_filter_stage(dst_root, chain_tail)
                    .is_some()
        } else {
            has_inline_lowpass
        };
        let needs_new_auto_filter = crate::evaluator::routing_graph::is_generator_module(&root_mod)
            && !dst_root.ends_with(crate::evaluator::AUTO_FILTER_SUFFIX)
            && !self.has_existing_or_immediate_filter(dst_root)
            && sorted.iter().any(|(k, v)| {
                !k.contains('.')
                    && ((k
                        .trim()
                        .eq_ignore_ascii_case(crate::types::constants::PARAM_LPF)
                        && !has_inline_lowpass)
                        || (!suppress_auto_filter
                            && Self::map_auto_filter_override_key(k).is_some_and(|f_param| {
                                if root_canon == crate::types::constants::MODULE_SAMPLER {
                                    k.trim().eq_ignore_ascii_case("drv")
                                        || (f_param == crate::types::constants::PARAM_CUTOFF
                                            && Self::expr_requests_hz_sampler_filter(v, env))
                                } else {
                                    !crate::evaluator::routing_graph::module_exposes_port(
                                        &root_canon,
                                        f_param,
                                    )
                                }
                            }))
                        || (Self::uses_companion_filter_env(&root_canon)
                            && Self::is_companion_filter_env_key(k)))
            });
        if needs_new_auto_filter {
            let _af = self.attach_companion_auto_filter(
                dst_root,
                serde_json::Value::from(Self::DEFAULT_AUTO_FILTER_CUTOFF_HZ),
                serde_json::Value::from(Self::DEFAULT_AUTO_FILTER_RES),
                serde_json::Value::from(ZERO_DRIVE),
            );
        }

        for (k, v) in sorted {
            let is_drum_pad = root_canon == crate::types::constants::MODULE_DRUM_MACHINE
                && k.split_once('.')
                    .is_some_and(|(pad, _)| crate::theory::drum_voice_note(pad).is_some());
            if !is_drum_pad && let Some((stage_sel, leaf_param)) = k.rsplit_once('.') {
                self.apply_cloned_stage_override(chain_tail, stage_sel, leaf_param, v, env);
                continue;
            }
            self.apply_single_cloned_root_override(
                (dst_root, chain_tail, &root_canon),
                cfg,
                k,
                v,
                env,
            );
        }

        let auto_filter_id = alloc::format!("{dst_root}{}", crate::evaluator::AUTO_FILTER_SUFFIX);
        if self.nodes.contains_key(&auto_filter_id) {
            if let Some(root_node) = self.nodes.get_mut(dst_root) {
                for key in [
                    crate::types::constants::PARAM_CUTOFF,
                    "cut",
                    crate::types::constants::PARAM_LPF,
                    crate::types::constants::PARAM_RES,
                    crate::types::constants::PARAM_RESONANCE,
                    crate::evaluator::constants::PARAM_DRIVE,
                    "drv",
                ] {
                    if root_canon == crate::types::constants::MODULE_SAMPLER
                        || !crate::evaluator::routing_graph::module_exposes_port(&root_canon, key)
                    {
                        root_node.params.remove(key);
                    }
                }
            }
            self.sync_companion_filter_env(dst_root, &auto_filter_id);
        }
    }

    fn apply_cloned_stage_override(
        &mut self,
        chain_tail: &str,
        stage_sel: &str,
        leaf_param: &str,
        v: &Expression,
        env: &mut Environment,
    ) {
        let Some(stage_id) = self.find_device_in_chain(chain_tail, stage_sel) else {
            return;
        };
        self.apply_cloned_stage_node_override(&stage_id, leaf_param, v, env);
    }

    pub(super) fn apply_cloned_stage_node_override(
        &mut self,
        stage_id: &str,
        leaf_param: &str,
        v: &Expression,
        env: &mut Environment,
    ) {
        if matches!(
            leaf_param.trim().to_ascii_lowercase().as_str(),
            "drv" | "drive"
        ) {
            self.promote_filter_stage_for_drive(stage_id);
        }
        let stage_mod = self
            .nodes
            .get(stage_id)
            .map_or_else(String::new, |n| n.module_type.clone());
        let stage_canon = crate::audio_engine_bridge::resolve_canonical_module(&stage_mod);
        let eff_leaf = crate::evaluator::positional_args::resolve_reverb_time_decay_key(
            &stage_canon,
            leaf_param,
            v,
        );
        let resolved_k = Self::resolve_override_param_key(&stage_canon, eff_leaf);
        let raw_val = self.eval_override_param_with_modulation(
            &stage_canon,
            stage_id,
            eff_leaf,
            &resolved_k,
            v,
            env,
        );
        if self.try_apply_secondary_audio_override(stage_id, eff_leaf, &raw_val) {
            return;
        }
        let coerced = coerce_freq_param_value(eff_leaf, Some(v), raw_val);
        if let Some(node) = self.nodes.get_mut(stage_id) {
            Self::clear_competing_param_aliases(
                &stage_canon,
                eff_leaf,
                &resolved_k,
                None,
                &mut node.params,
            );
            let insert_key = if (eff_leaf.eq_ignore_ascii_case("wid") && resolved_k == "width")
                || (eff_leaf.eq_ignore_ascii_case("drv")
                    && resolved_k == crate::evaluator::constants::PARAM_DRIVE)
            {
                resolved_k.as_str()
            } else {
                eff_leaf
            };
            crate::evaluator::routing_graph::insert_normalized_node_param(
                &stage_canon,
                insert_key,
                coerced,
                matches!(v, Expression::NoteLiteral { .. }),
                &mut node.params,
            );
        }
    }

    fn try_apply_secondary_audio_override(
        &mut self,
        target_id: &str,
        param_key: &str,
        val: &RuntimeValue,
    ) -> bool {
        let lower = param_key.to_ascii_lowercase();
        let port_name = match lower.as_str() {
            "carrier" => "carrier",
            "modulator" => "modulator",
            "sidechain" | "sc" => "sidechain",
            _ => return false,
        };
        let RuntimeValue::NodeRef(raw_src_id) = val else {
            return false;
        };
        self.connections.retain(|c| {
            if c.is_modulation || c.target_id != target_id {
                return true;
            }
            match c.target_param.as_deref() {
                Some("sidechain" | "sc") => port_name != "sidechain",
                Some(p) => !p.eq_ignore_ascii_case(port_name),
                None => true,
            }
        });
        let src_id = if matches!(port_name, "carrier" | "modulator") {
            self.rename_cloned_inline_resample_aux(target_id, port_name, raw_src_id)
        } else {
            raw_src_id.clone()
        };
        let src_root = crate::evaluator::routing_graph::find_root_generator(
            &src_id,
            &self.nodes,
            &self.connections,
        );
        let src_tail = crate::evaluator::routing_graph::find_chain_tail(
            &src_id,
            &self.nodes,
            &self.connections,
        );
        if matches!(port_name, "carrier" | "modulator") {
            self.connections.retain(|c| {
                !((c.source_id == src_tail || c.source_id == src_id || c.source_id == src_root)
                    && crate::types::constants::is_terminal_node(&c.target_id)
                    && !c.is_modulation
                    && c.target_param.is_none())
            });
            self.explicitly_routed_sources.insert(src_tail.clone());
            self.explicitly_routed_sources.insert(src_id);
            self.explicitly_routed_sources.insert(src_root);
        }
        self.connections.push(crate::types::AudioConnection {
            source_id: src_tail,
            source_port: None,
            target_id: target_id.to_string(),
            is_modulation: false,
            target_param: Some(port_name.to_string()),
            mod_amount: None,
            mod_offset: None,
            mod_via: None,
        });
        true
    }

    fn rename_cloned_inline_resample_aux(
        &mut self,
        fx_id: &str,
        port_name: &str,
        src_id: &str,
    ) -> String {
        const RESAMPLE_NODE_PREFIX: &str = "resample_";
        if !src_id.starts_with(RESAMPLE_NODE_PREFIX) {
            return src_id.to_string();
        }
        let Some(mut node_cfg) = self.nodes.remove(src_id) else {
            return src_id.to_string();
        };
        let base_id = alloc::format!("{fx_id}_{port_name}");
        let stage_aux_id = if self.nodes.contains_key(&base_id) {
            let unique_id = alloc::format!("{base_id}_{}", self.inline_counter);
            self.inline_counter += 1;
            unique_id
        } else {
            base_id
        };
        node_cfg.id.clone_from(&stage_aux_id);
        self.nodes.insert(stage_aux_id.clone(), node_cfg);
        for conn in &mut self.connections {
            if conn.source_id == src_id {
                conn.source_id.clone_from(&stage_aux_id);
            }
            if conn.target_id == src_id {
                conn.target_id.clone_from(&stage_aux_id);
            }
        }
        if self.explicitly_routed_sources.remove(src_id) {
            self.explicitly_routed_sources.insert(stage_aux_id.clone());
        }
        stage_aux_id
    }

    pub(in crate::evaluator::statements) fn sync_static_auto_filter_param(
        &mut self,
        node_id: &str,
        param_name: &str,
        val: &RuntimeValue,
    ) {
        if node_id.ends_with(crate::evaluator::AUTO_FILTER_SUFFIX) {
            return;
        }
        let auto_filter_id = alloc::format!("{node_id}{}", crate::evaluator::AUTO_FILTER_SUFFIX);
        if Self::is_companion_filter_env_key(param_name) {
            let gen_canon = self.nodes.get(node_id).map_or_else(String::new, |n| {
                crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
            });
            if Self::uses_companion_filter_env(&gen_canon) {
                if let Some(root_node) = self.nodes.get_mut(node_id) {
                    crate::evaluator::routing_graph::insert_normalized_node_param(
                        &gen_canon,
                        param_name,
                        val.clone(),
                        false,
                        &mut root_node.params,
                    );
                }
                if !self.nodes.contains_key(&auto_filter_id)
                    && !self.has_existing_or_immediate_filter(node_id)
                {
                    let _af = self.attach_companion_auto_filter(
                        node_id,
                        serde_json::Value::from(Self::DEFAULT_AUTO_FILTER_CUTOFF_HZ),
                        serde_json::Value::from(Self::DEFAULT_AUTO_FILTER_RES),
                        serde_json::Value::from(ZERO_DRIVE),
                    );
                } else {
                    self.sync_companion_filter_env(node_id, &auto_filter_id);
                }
            }
            return;
        }
        let Some(filter_param) = Self::map_auto_filter_override_key(param_name) else {
            return;
        };
        let Some(filter_node) = self.nodes.get_mut(&auto_filter_id) else {
            return;
        };
        filter_node.params.remove(param_name);
        filter_node.params.remove(filter_param);
        if filter_param == crate::types::constants::PARAM_RESONANCE {
            filter_node
                .params
                .remove(crate::types::constants::PARAM_RES);
        }
        if filter_param == crate::evaluator::constants::PARAM_DRIVE {
            let raw_drive = val.as_f64().max(ZERO_DRIVE);
            filter_node
                .params
                .insert(filter_param.to_string(), serde_json::Value::from(raw_drive));
        } else {
            crate::evaluator::routing_graph::insert_normalized_node_param(
                crate::types::constants::MODULE_LADDER_FILTER,
                filter_param,
                val.clone(),
                false,
                &mut filter_node.params,
            );
        }
    }

    #[must_use]
    pub(super) fn map_auto_filter_override_key(k: &str) -> Option<&'static str> {
        match k.to_ascii_lowercase().as_str() {
            "cutoff" | "cut" | "lpf" => Some(crate::types::constants::PARAM_CUTOFF),
            "res" | "resonance" => Some(crate::types::constants::PARAM_RESONANCE),
            "drive" | "drv" => Some(crate::evaluator::constants::PARAM_DRIVE),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn normalize_single_fx_stage_override_map(
        &self,
        stage_id: &str,
        cfg: &HashMap<String, Expression>,
    ) -> HashMap<String, Expression> {
        let mut out = HashMap::with_capacity(cfg.len());
        for (k, v) in cfg {
            let key_out = if k.trim().eq_ignore_ascii_case("drv")
                && self.node_declares_param(stage_id, crate::evaluator::constants::PARAM_DRIVE)
            {
                crate::evaluator::constants::PARAM_DRIVE.to_string()
            } else {
                k.clone()
            };
            out.insert(key_out, v.clone());
        }
        out
    }

    fn insert_cloned_root_override_param(
        &mut self,
        (dst_root, root_canon): (&str, &str),
        (eff_k, resolved_k): (&str, &str),
        cfg: &HashMap<String, Expression>,
        v: &Expression,
        coerced: &RuntimeValue,
        is_note_lit: bool,
    ) {
        let Some(node) = self.nodes.get_mut(dst_root) else {
            return;
        };
        Self::clear_competing_param_aliases(
            root_canon,
            eff_k,
            resolved_k,
            Some(cfg),
            &mut node.params,
        );
        let hinted = crate::evaluator::positional_args::apply_drum_pitch_unit_hint(
            root_canon,
            eff_k,
            v,
            coerced.clone(),
            &mut node.params,
        );
        let insert_key = if eff_k.eq_ignore_ascii_case("drv")
            && root_canon != crate::types::constants::MODULE_POLY_SYNTH
            && crate::evaluator::routing_graph::module_exposes_port(
                root_canon,
                crate::evaluator::constants::PARAM_DRIVE,
            ) {
            crate::evaluator::constants::PARAM_DRIVE
        } else {
            eff_k
        };
        crate::evaluator::routing_graph::insert_normalized_node_param(
            root_canon,
            insert_key,
            hinted,
            is_note_lit,
            &mut node.params,
        );
    }

    fn apply_single_cloned_root_override(
        &mut self,
        (dst_root, chain_tail, root_canon): (&str, &str, &str),
        cfg: &HashMap<String, Expression>,
        k: &str,
        v: &Expression,
        env: &mut Environment,
    ) {
        if k.trim().eq_ignore_ascii_case("hpf") {
            self.apply_cloned_hpf_override(dst_root, chain_tail, k, v, env);
            return;
        }
        if k.trim()
            .eq_ignore_ascii_case(crate::types::constants::PARAM_FILTER_TYPE)
            && self.try_apply_cloned_filter_type_override(dst_root, chain_tail, k, v, env)
        {
            return;
        }
        let auto_filter_id = alloc::format!("{dst_root}{}", crate::evaluator::AUTO_FILTER_SUFFIX);
        let auto_filter_param = self
            .nodes
            .contains_key(&auto_filter_id)
            .then(|| Self::map_auto_filter_override_key(k))
            .flatten();
        let root_has_explicit_filter_param =
            Self::map_auto_filter_override_key(k).is_some_and(|f_param| {
                self.nodes.get(dst_root).is_some_and(|n| {
                    n.params.contains_key(f_param)
                        || (f_param == crate::types::constants::PARAM_RESONANCE
                            && n.params.contains_key(crate::types::constants::PARAM_RES))
                })
            });
        if auto_filter_param.is_none()
            && let Some(f_param) = Self::map_auto_filter_override_key(k)
            && (k
                .trim()
                .eq_ignore_ascii_case(crate::types::constants::PARAM_LPF)
                || root_canon == crate::types::constants::MODULE_SAMPLER
                || !self.node_declares_param(dst_root, f_param)
                || !root_has_explicit_filter_param)
            && self
                .try_apply_cloned_inline_filter_override(dst_root, chain_tail, k, f_param, v, env)
        {
            return;
        }
        let root_mod = if self.voice_configs.contains_key(dst_root) {
            "Voice".to_string()
        } else {
            self.nodes
                .get(dst_root)
                .map_or_else(String::new, |n| n.module_type.clone())
        };
        if auto_filter_param.is_none()
            && let Some(stage_id) = self.resolve_downstream_bare_override_stage(
                dst_root, chain_tail, &root_mod, root_canon, k, env,
            )
        {
            self.apply_cloned_stage_node_override(&stage_id, k, v, env);
            return;
        }
        if let Some(f_param) = auto_filter_param {
            self.clear_target_param_modulation(&auto_filter_id, k, f_param);
        }
        let eff_k =
            crate::evaluator::positional_args::resolve_reverb_time_decay_key(root_canon, k, v);
        let conn_start = self.connections.len();
        let resolved_k = Self::resolve_override_param_key(root_canon, eff_k);
        let raw_val = self.eval_override_param_with_modulation(
            root_canon,
            dst_root,
            eff_k,
            &resolved_k,
            v,
            env,
        );
        if self.try_apply_secondary_audio_override(dst_root, eff_k, &raw_val) {
            return;
        }
        let coerced = coerce_freq_param_value(eff_k, Some(v), raw_val);
        let is_note_lit = matches!(v, Expression::NoteLiteral { .. });
        let skip_root_insert = auto_filter_param.is_some()
            && eff_k
                .trim()
                .eq_ignore_ascii_case(crate::types::constants::PARAM_LPF);
        if !skip_root_insert {
            self.insert_cloned_root_override_param(
                (dst_root, root_canon),
                (eff_k, &resolved_k),
                cfg,
                v,
                &coerced,
                is_note_lit,
            );
        }
        if let Some(f_param) = auto_filter_param {
            self.sync_cloned_auto_filter_override(
                (&auto_filter_id, dst_root, root_canon),
                (eff_k, f_param),
                &coerced,
                is_note_lit,
                conn_start,
            );
        }
    }

    fn try_apply_cloned_inline_filter_override(
        &mut self,
        dst_root: &str,
        chain_tail: &str,
        k: &str,
        f_param: &str,
        v: &Expression,
        env: &mut Environment,
    ) -> bool {
        let stage_id = if f_param == crate::evaluator::constants::PARAM_DRIVE {
            let has_native_drive_stage = self
                .collect_downstream_inline_stages(dst_root, chain_tail)
                .iter()
                .any(|sid| self.node_declares_param(sid, crate::evaluator::constants::PARAM_DRIVE));
            if has_native_drive_stage {
                return false;
            }
            let _promoted = self.promote_chain_lowpass_to_ladder_for_drive(chain_tail);
            let Some(cand) = self
                .find_chain_filter_stage(dst_root, chain_tail, false)
                .or_else(|| self.find_any_chain_filter_stage(dst_root, chain_tail))
            else {
                return false;
            };
            self.promote_filter_stage_for_drive(&cand);
            cand
        } else if k
            .trim()
            .eq_ignore_ascii_case(crate::types::constants::PARAM_LPF)
        {
            let Some(cand) = self.find_chain_filter_stage(dst_root, chain_tail, false) else {
                return false;
            };
            cand
        } else {
            let Some(cand) = self
                .find_chain_filter_stage(dst_root, chain_tail, false)
                .or_else(|| self.find_any_chain_filter_stage(dst_root, chain_tail))
            else {
                return false;
            };
            cand
        };
        if stage_id == dst_root || !self.nodes.contains_key(&stage_id) {
            return false;
        }
        let stage_mod = self
            .nodes
            .get(&stage_id)
            .map_or_else(String::new, |n| n.module_type.clone());
        let stage_canon = crate::audio_engine_bridge::resolve_canonical_module(&stage_mod);
        let resolved_k = Self::resolve_override_param_key(&stage_canon, f_param);
        let raw_val = self.eval_override_param_with_modulation(
            &stage_canon,
            &stage_id,
            k,
            &resolved_k,
            v,
            env,
        );
        let coerced = coerce_freq_param_value(k, Some(v), raw_val);
        let is_note_lit = matches!(v, Expression::NoteLiteral { .. });
        if let Some(node) = self.nodes.get_mut(&stage_id) {
            Self::clear_competing_param_aliases(
                &stage_canon,
                k,
                &resolved_k,
                None,
                &mut node.params,
            );
            node.params.remove(f_param);
            if stage_canon == crate::types::constants::MODULE_LADDER_FILTER
                && f_param == crate::evaluator::constants::PARAM_DRIVE
            {
                let raw_drive = coerced.as_f64().max(ZERO_DRIVE);
                node.params
                    .insert(f_param.to_string(), serde_json::Value::from(raw_drive));
            } else {
                crate::evaluator::routing_graph::insert_normalized_node_param(
                    &stage_canon,
                    f_param,
                    coerced,
                    is_note_lit,
                    &mut node.params,
                );
            }
        }
        if let Some(root_node) = self.nodes.get_mut(dst_root) {
            root_node.params.remove(k);
            root_node.params.remove(f_param);
        }
        true
    }

    fn sync_cloned_auto_filter_override(
        &mut self,
        (auto_filter_id, dst_root, root_canon): (&str, &str, &str),
        (raw_key, filter_param): (&str, &str),
        coerced: &RuntimeValue,
        is_note_lit: bool,
        conn_start: usize,
    ) {
        let ladder_mod = crate::types::constants::MODULE_LADDER_FILTER;
        let mut had_mirrored_mod = false;
        if crate::audio_engine_bridge::resolve_modulation_target_port(ladder_mod, filter_param)
            .is_some()
        {
            let mirrored: Vec<crate::types::AudioConnection> = self
                .connections
                .get(conn_start..)
                .unwrap_or(&[])
                .iter()
                .filter(|c| c.is_modulation && c.target_id == dst_root)
                .map(|c| {
                    let mut m = c.clone();
                    m.target_id = auto_filter_id.to_string();
                    m.target_param = Some(filter_param.to_string());
                    m
                })
                .collect();
            had_mirrored_mod = !mirrored.is_empty();
            if had_mirrored_mod
                && (root_canon == crate::types::constants::MODULE_SAMPLER
                    || crate::audio_engine_bridge::resolve_modulation_target_port(
                        root_canon, raw_key,
                    )
                    .is_none())
                && conn_start <= self.connections.len()
            {
                let mut idx = 0usize;
                self.connections.retain(|c| {
                    let keep = idx < conn_start || !(c.is_modulation && c.target_id == dst_root);
                    idx += 1;
                    keep
                });
            }
            self.connections.extend(mirrored);
        }
        if let Some(filter_node) = self.nodes.get_mut(auto_filter_id) {
            filter_node.params.remove(raw_key);
            filter_node.params.remove(filter_param);
            if filter_param == crate::types::constants::PARAM_RESONANCE {
                filter_node
                    .params
                    .remove(crate::types::constants::PARAM_RES);
            }
            if filter_param == crate::evaluator::constants::PARAM_DRIVE {
                let raw_drive = coerced.as_f64().max(ZERO_DRIVE);
                filter_node
                    .params
                    .insert(filter_param.to_string(), serde_json::Value::from(raw_drive));
            } else {
                let effective_val = if filter_param == crate::types::constants::PARAM_CUTOFF
                    && had_mirrored_mod
                    && coerced.as_f64() <= UNITY_LADDER_DRIVE
                    && (root_canon == crate::types::constants::MODULE_SAMPLER
                        || crate::audio_engine_bridge::resolve_modulation_target_port(
                            root_canon, raw_key,
                        )
                        .is_none())
                {
                    RuntimeValue::Number(Self::DEFAULT_AUTO_FILTER_CUTOFF_HZ)
                } else {
                    coerced.clone()
                };
                crate::evaluator::routing_graph::insert_normalized_node_param(
                    ladder_mod,
                    filter_param,
                    effective_val,
                    is_note_lit,
                    &mut filter_node.params,
                );
            }
        }
    }

    pub(crate) fn attach_companion_auto_filter(
        &mut self,
        name: &str,
        mut cutoff_val: serde_json::Value,
        res_val: serde_json::Value,
        drive_val: serde_json::Value,
    ) -> String {
        let ladder_mod = crate::types::constants::MODULE_LADDER_FILTER;
        let filter_name = alloc::format!("{name}{}", crate::evaluator::AUTO_FILTER_SUFFIX);
        let gen_canonical = self.nodes.get(name).map_or_else(String::new, |n| {
            crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
        });
        let drive_mod_sources: Vec<String> = match self
            .nodes
            .get_mut(name)
            .and_then(|n| n.params.remove(super::PARAM_DRIVE_MOD_SOURCES))
        {
            Some(serde_json::Value::Array(arr)) => arr
                .into_iter()
                .filter_map(|item| match item {
                    serde_json::Value::String(s) => Some(s),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        let mut mirrored = Vec::new();
        for conn in &self.connections {
            if !conn.is_modulation || conn.target_id != name {
                continue;
            }
            let mapped_param = conn.target_param.as_deref().and_then(|tp| {
                Self::map_auto_filter_override_key(tp).or_else(|| {
                    (tp.eq_ignore_ascii_case("timbre")
                        && drive_mod_sources.iter().any(|s| s == &conn.source_id))
                    .then_some(crate::evaluator::constants::PARAM_DRIVE)
                })
            });
            if let Some(f_param) = mapped_param
                && crate::audio_engine_bridge::resolve_modulation_target_port(ladder_mod, f_param)
                    .is_some()
            {
                let mut m = conn.clone();
                m.target_id.clone_from(&filter_name);
                m.target_param = Some(f_param.to_string());
                mirrored.push(m);
            }
        }
        if cutoff_val.as_f64() == Some(ZERO_CUTOFF_HZ)
            && !mirrored.is_empty()
            && !gen_canonical.is_empty()
            && crate::audio_engine_bridge::resolve_modulation_target_port(
                &gen_canonical,
                crate::types::constants::PARAM_CUTOFF,
            )
            .is_none()
        {
            cutoff_val = serde_json::Value::from(Self::DEFAULT_AUTO_FILTER_CUTOFF_HZ);
        }
        let f_params = HashMap::from([
            (
                crate::types::constants::PARAM_CUTOFF.to_string(),
                cutoff_val,
            ),
            (
                crate::types::constants::PARAM_RESONANCE.to_string(),
                res_val,
            ),
            (
                crate::evaluator::constants::PARAM_DRIVE.to_string(),
                drive_val,
            ),
        ]);
        self.nodes.insert(
            filter_name.clone(),
            crate::types::AudioNodeConfig {
                id: filter_name.clone(),
                module_type: ladder_mod.to_string(),
                params: f_params,
            },
        );
        self.splice_auto_filter_connections(name, &filter_name, &gen_canonical, mirrored);
        self.sync_companion_filter_env(name, &filter_name);
        filter_name
    }

    pub(super) fn splice_auto_filter_connections(
        &mut self,
        name: &str,
        filter_name: &str,
        gen_canonical: &str,
        mirrored: Vec<crate::types::AudioConnection>,
    ) {
        let is_primary_audio_port =
            |p: Option<&str>| matches!(p, None | Some("in" | "audio_in" | "input"));
        let mut downstream_targets: Vec<(Option<String>, String, Option<String>)> = self
            .connections
            .iter()
            .filter(|c| {
                c.source_id == name
                    && !c.is_modulation
                    && is_primary_audio_port(c.target_param.as_deref())
            })
            .map(|c| {
                (
                    c.source_port.clone(),
                    c.target_id.clone(),
                    c.target_param.clone(),
                )
            })
            .collect();
        if downstream_targets
            .iter()
            .any(|(_, tgt, _)| !crate::types::constants::is_terminal_node(tgt))
        {
            downstream_targets
                .retain(|(_, tgt, _)| !crate::types::constants::is_terminal_node(tgt));
        }
        self.connections.retain(|c| {
            if c.source_id == name
                && !c.is_modulation
                && is_primary_audio_port(c.target_param.as_deref())
            {
                return false;
            }
            if c.is_modulation
                && c.target_id == name
                && let Some(ref raw_p) = c.target_param
                && Self::map_auto_filter_override_key(raw_p).is_some()
            {
                return !gen_canonical.is_empty()
                    && gen_canonical != crate::types::constants::MODULE_SAMPLER
                    && crate::audio_engine_bridge::resolve_modulation_target_port(
                        gen_canonical,
                        raw_p,
                    )
                    .is_some();
            }
            true
        });
        self.connections
            .push(crate::types::AudioConnection::audio(name, filter_name));
        if downstream_targets
            .iter()
            .any(|(_, tgt, _)| !crate::types::constants::is_terminal_node(tgt))
        {
            for (src_port, tgt_id, tgt_param) in downstream_targets {
                self.connections.push(crate::types::AudioConnection {
                    source_id: filter_name.to_string(),
                    source_port: src_port,
                    target_id: tgt_id,
                    is_modulation: false,
                    target_param: tgt_param,
                    mod_amount: None,
                    mod_offset: None,
                    mod_via: None,
                });
            }
        } else {
            self.connections.push(crate::types::AudioConnection::audio(
                filter_name,
                crate::evaluator::constants::NODE_MASTER,
            ));
        }
        self.connections.extend(mirrored);
    }
}
