//! Helper routines for `bind_generator_result` and companion `{name}_filter` renaming.

use alloc::vec::Vec;

use super::{
    AUTO_FILTER_SUFFIX, AudioNodeConfig, Environment, Evaluator, Expression, HashMap,
    MODULE_DRUM_MACHINE, MODULE_LADDER_FILTER, MODULE_POLY_SYNTH, MODULE_SAMPLER, NODE_MASTER,
    NODE_OUT, PARAM_CUTOFF, PARAM_DRIVE, PARAM_GAIN, PARAM_LPF, PARAM_RES, PARAM_RESONANCE,
    PARAM_TYPE, RuntimeValue, String, ToString, binding_node_id, format, is_explicit_filter_module,
    is_polysynth_archetype_callee, role_default_gain, role_from_name, routing_graph,
};

const ZERO_DRIVE: f64 = 0.0;
const PARAM_BUS_MEMBERS: &str = "bus_members";

const AUTO_HPF_SUFFIX: &str = "_hpf";

impl Evaluator {
    #[must_use]
    fn configured_node_filter_type_id(node: &AudioNodeConfig) -> Option<f64> {
        for key in ["filter_type", "type", "mode"] {
            if let Some(val) = node.params.get(key) {
                if let Some(num) = val.as_f64() {
                    return Some(num);
                }
                if let Some(s) = val.as_str()
                    && let Some(fid) =
                        crate::audio_engine_bridge::instrument_params::encode_filter_type_id(s)
                {
                    return Some(f64::from(fid));
                }
            }
        }
        None
    }

    #[must_use]
    pub(crate) fn is_lowpass_filter_stage_node(node: &AudioNodeConfig) -> bool {
        let canonical = crate::audio_engine_bridge::resolve_canonical_module(&node.module_type);
        if !matches!(
            canonical.as_str(),
            "LowPass"
                | "LadderFilter"
                | "ZdfFilter"
                | "SallenKey"
                | "StateVariableFilter"
                | "BiquadFilter"
                | "AutoFilter"
                | "DjFilter"
        ) {
            return false;
        }
        let ft = Self::configured_node_filter_type_id(node);
        matches!(
            crate::audio_engine_bridge::FilterResponseFamily::from_module_and_params(
                &canonical,
                ft,
                Some(&node.id),
            ),
            crate::audio_engine_bridge::FilterResponseFamily::LowPass
                | crate::audio_engine_bridge::FilterResponseFamily::Unspecified
        )
    }

    #[must_use]
    pub(crate) fn is_any_filter_stage_node(node: &AudioNodeConfig) -> bool {
        let canonical = crate::audio_engine_bridge::resolve_canonical_module(&node.module_type);
        is_explicit_filter_module(&canonical)
    }

    #[must_use]
    pub(crate) fn is_highpass_filter_stage_node(node: &AudioNodeConfig) -> bool {
        let canonical = crate::audio_engine_bridge::resolve_canonical_module(&node.module_type);
        if !is_explicit_filter_module(&canonical) {
            return false;
        }
        let ft = Self::configured_node_filter_type_id(node);
        crate::audio_engine_bridge::FilterResponseFamily::from_module_and_params(
            &canonical,
            ft,
            Some(&node.id),
        ) == crate::audio_engine_bridge::FilterResponseFamily::HighPass
    }

    #[must_use]
    pub(crate) fn has_existing_or_immediate_filter(&self, name: &str) -> bool {
        if self
            .nodes
            .contains_key(&format!("{name}{AUTO_FILTER_SUFFIX}"))
        {
            return true;
        }
        let mut cur = name.to_string();
        let mut visited = hashbrown::HashSet::new();
        while visited.insert(cur.clone()) {
            let next_opt = self
                .connections
                .iter()
                .find(|c| {
                    c.source_id == cur
                        && !c.is_modulation
                        && matches!(
                            c.target_param.as_deref(),
                            None | Some("in" | "audio_in" | "input")
                        )
                        && !crate::types::constants::is_terminal_node(&c.target_id)
                })
                .map(|c| c.target_id.clone());
            let Some(next_id) = next_opt else {
                break;
            };
            if self
                .nodes
                .get(&next_id)
                .is_some_and(Self::is_lowpass_filter_stage_node)
            {
                return true;
            }
            cur = next_id;
        }
        false
    }

    fn rename_companion_node_by_suffix(&mut self, old_root: &str, new_root: &str, suffix: &str) {
        let old_id = format!("{old_root}{suffix}");
        let Some(mut cfg) = self.nodes.remove(&old_id) else {
            return;
        };
        let new_id = format!("{new_root}{suffix}");
        self.connections
            .retain(|c| c.source_id != new_id || c.is_modulation);
        cfg.id.clone_from(&new_id);
        self.nodes.insert(new_id.clone(), cfg);
        for conn in &mut self.connections {
            if conn.source_id == old_id {
                conn.source_id.clone_from(&new_id);
            }
            if conn.target_id == old_id {
                conn.target_id.clone_from(&new_id);
            }
        }
        if self.explicitly_routed_sources.remove(&old_id) {
            self.explicitly_routed_sources.insert(new_id.clone());
        }
        self.retarget_events(&old_id, &new_id);
    }

    fn rename_companion_auto_filter(&mut self, old_root: &str, new_root: &str) {
        if old_root == new_root || new_root.ends_with(AUTO_FILTER_SUFFIX) {
            return;
        }
        self.rename_companion_node_by_suffix(old_root, new_root, AUTO_FILTER_SUFFIX);
        self.rename_companion_node_by_suffix(old_root, new_root, AUTO_HPF_SUFFIX);
        self.rename_companion_node_by_suffix(
            old_root,
            new_root,
            crate::evaluator::statements::preset_overrides::AUTO_FILTER_ENV_SUFFIX,
        );
    }

    fn prepare_renamed_generator_node(
        &mut self,
        mut existing: AudioNodeConfig,
        target_to_rename: &str,
        name: &str,
    ) -> (
        AudioNodeConfig,
        bool,
        bool,
        (serde_json::Value, serde_json::Value, serde_json::Value),
    ) {
        existing.id = name.to_string();
        if let Some(vcfg) = self.voice_configs.remove(target_to_rename) {
            self.voice_configs.insert(name.to_string(), vcfg);
        }
        let ctor_prefix = target_to_rename
            .rsplit_once('_')
            .map_or(target_to_rename, |(p, _)| p);
        if existing.module_type == MODULE_DRUM_MACHINE && !existing.params.contains_key(PARAM_TYPE)
        {
            if crate::theory::drum_voice_note(name).is_some() {
                existing
                    .params
                    .insert(PARAM_TYPE.to_string(), serde_json::Value::from(name));
            } else if matches!(
                ctor_prefix,
                "kick" | "snare" | "clap" | "hat" | "hats" | "perc" | "ride"
            ) {
                existing
                    .params
                    .insert(PARAM_TYPE.to_string(), serde_json::Value::from(ctor_prefix));
            }
        }
        let is_voice_generator = self.voice_configs.contains_key(name);
        if !self.automix_off
            && !is_voice_generator
            && routing_graph::is_generator_module(&existing.module_type)
            && !routing_graph::user_set_level(&existing.params)
        {
            existing.params.insert(
                PARAM_GAIN.to_string(),
                serde_json::Value::from(f64::from(role_default_gain(role_from_name(name)))),
            );
        }
        let is_sampler_with_filter_arg = existing.module_type == MODULE_SAMPLER
            && (existing.params.contains_key(PARAM_LPF)
                || existing.params.contains_key("drv")
                || existing
                    .params
                    .get(PARAM_CUTOFF)
                    .or_else(|| existing.params.get("cut"))
                    .and_then(serde_json::Value::as_f64)
                    .is_some_and(|v| v > 1.0)
                || self.connections.iter().any(|c| {
                    c.is_modulation
                        && c.target_id == target_to_rename
                        && matches!(c.target_param.as_deref(), Some("cutoff" | "cut" | "lpf"))
                }));
        let wants_auto_filter = routing_graph::is_generator_module(&existing.module_type)
            && !name.ends_with(AUTO_FILTER_SUFFIX)
            && (is_polysynth_archetype_callee(ctor_prefix)
                || is_sampler_with_filter_arg
                || existing
                    .params
                    .keys()
                    .any(|k| routing_graph::arg_requests_auto_filter(&existing.module_type, k)));
        let (cutoff_val, res_val, drive_val) = Self::extract_auto_filter_params(&existing.params);
        if crate::audio_engine_bridge::waveform_for_callee(ctor_prefix).is_some()
            && existing
                .params
                .keys()
                .all(|k| k == crate::types::constants::PARAM_WAVEFORM || k == PARAM_GAIN)
            && let Some(prev_node) = self.nodes.get(name)
            && prev_node.module_type == existing.module_type
        {
            let mut merged_params = prev_node.params.clone();
            for (k, v) in existing.params {
                merged_params.insert(k, v);
            }
            existing.params = merged_params;
        }
        (
            existing,
            is_sampler_with_filter_arg,
            wants_auto_filter,
            (cutoff_val, res_val, drive_val),
        )
    }

    fn apply_generator_node_rename(
        &mut self,
        target_to_rename: &str,
        name: &str,
        node_id: &str,
        root_id: &str,
    ) {
        self.connections
            .retain(|c| c.source_id != name || c.is_modulation);
        let Some(existing) = self.nodes.remove(target_to_rename) else {
            return;
        };
        let (
            existing,
            _is_sampler_with_filter_arg,
            wants_auto_filter,
            (cutoff_val, res_val, drive_val),
        ) = self.prepare_renamed_generator_node(existing, target_to_rename, name);
        let is_voice_generator = self.voice_configs.contains_key(name);
        self.nodes.insert(name.to_string(), existing);
        for conn in &mut self.connections {
            if conn.source_id == target_to_rename {
                conn.source_id = name.to_string();
            }
            if conn.target_id == target_to_rename {
                conn.target_id = name.to_string();
            }
        }
        self.rename_companion_auto_filter(target_to_rename, name);
        self.connections.retain(|c| {
            (c.source_id != c.target_id || c.is_modulation)
                && !(name == NODE_MASTER && c.source_id == NODE_MASTER && !c.is_modulation)
        });
        if is_voice_generator
            && let Some(voice_gain_id) = self.find_voice_post_gain_node(name)
            && let Some(gain_node) = self.nodes.get_mut(&voice_gain_id)
            && !routing_graph::user_set_level(&gain_node.params)
        {
            let default_gain = if self.automix_off {
                crate::evaluator::expressions::voice_and_resample::VOICE_UNITY_GAIN_LINEAR
            } else {
                f64::from(role_default_gain(role_from_name(name)))
            };
            gain_node.params.insert(
                PARAM_GAIN.to_string(),
                serde_json::Value::from(default_gain),
            );
        }
        if wants_auto_filter && !self.has_existing_or_immediate_filter(name) {
            self.strip_moved_auto_filter_params(name);
            let _filter_name =
                self.attach_companion_auto_filter(name, cutoff_val, res_val, drive_val);
        } else if node_id == root_id {
            self.connections.retain(|c| {
                !(c.source_id == name
                    && crate::types::constants::is_terminal_node(&c.target_id)
                    && !c.is_modulation
                    && c.target_param.is_none())
            });
        }
        if let Some(root_node) = self.nodes.get_mut(name) {
            root_node
                .params
                .remove(crate::evaluator::statements::preset_overrides::PARAM_DRIVE_MOD_SOURCES);
        }
        if self.explicitly_routed_sources.remove(target_to_rename) {
            self.explicitly_routed_sources.insert(name.to_string());
        }
        self.retarget_events(target_to_rename, name);
    }

    #[must_use]
    pub(crate) fn extract_auto_filter_params(
        params: &HashMap<String, serde_json::Value>,
    ) -> (serde_json::Value, serde_json::Value, serde_json::Value) {
        let cutoff_val = params
            .get(PARAM_LPF)
            .or_else(|| params.get(PARAM_CUTOFF))
            .cloned()
            .unwrap_or_else(|| serde_json::Value::from(Self::DEFAULT_AUTO_FILTER_CUTOFF_HZ));
        let res_val = params
            .get(PARAM_RES)
            .or_else(|| params.get(PARAM_RESONANCE))
            .cloned()
            .unwrap_or_else(|| serde_json::Value::from(Self::DEFAULT_AUTO_FILTER_RES));
        let drive_num = params
            .get(PARAM_DRIVE)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(ZERO_DRIVE)
            .max(ZERO_DRIVE);
        (cutoff_val, res_val, serde_json::Value::from(drive_num))
    }

    pub(crate) fn strip_moved_auto_filter_params(&mut self, root_id: &str) {
        if let Some(root_node) = self.nodes.get_mut(root_id) {
            let root_canon =
                crate::audio_engine_bridge::resolve_canonical_module(&root_node.module_type);
            for k in [
                PARAM_CUTOFF,
                "cut",
                PARAM_LPF,
                PARAM_RES,
                PARAM_RESONANCE,
                PARAM_DRIVE,
                "drv",
            ] {
                if root_canon == MODULE_SAMPLER
                    || !routing_graph::module_exposes_port(&root_canon, k)
                {
                    root_node.params.remove(k);
                }
            }
        }
    }

    /// Binds a variable to a generator/effect chain, renaming the chain's root generator node (and
    /// any companion `{tmp}_filter`) to `name`, while binding the variable to the chain tail.
    pub(crate) fn bind_generator_result(
        &mut self,
        name: &str,
        node_id: &str,
        env: &mut Environment,
    ) {
        let binding_name = name;
        let root_id = routing_graph::find_root_generator(node_id, &self.nodes, &self.connections);
        let chain_entry =
            if root_id == node_id && crate::types::constants::is_terminal_node(binding_name) {
                self.resolve_audio_chain_entry(node_id, "")
            } else {
                root_id.clone()
            };
        let has_inline_fx_chain = node_id != chain_entry && self.nodes.contains_key(&chain_entry);
        let target_to_rename = if has_inline_fx_chain {
            chain_entry
        } else {
            node_id.to_string()
        };
        // Only fold terminal-alias bindings (`master`, `main`, `out`, `dac`) onto `NODE_MASTER`
        // when there is NO inline FX chain AND the target is not a `Bus` summing mixer. Otherwise
        // renaming a pre-FX `Bus` root to `NODE_MASTER` (e.g. `main = Bus(...).limit(...)`) would
        // trigger the terminal outgoing-edge strip and silently sever the entire FX/limiter chain.
        let is_bus_mixer = self
            .nodes
            .get(&target_to_rename)
            .is_some_and(|n| n.params.contains_key(PARAM_BUS_MEMBERS));
        let keep_non_terminal_root = crate::types::constants::is_terminal_node(binding_name)
            && (has_inline_fx_chain || is_bus_mixer);
        if crate::types::constants::is_terminal_node(binding_name) {
            if has_inline_fx_chain && !is_bus_mixer {
                self.custom_master_entry = Some(target_to_rename.clone());
            } else if !keep_non_terminal_root {
                self.custom_master_entry = None;
            }
        }
        let name = if keep_non_terminal_root {
            target_to_rename.as_str()
        } else {
            binding_node_id(binding_name)
        };
        if let Some(diag) =
            crate::capabilities::frozen_tracks::settle_held_error_for_track(&target_to_rename, name)
        {
            self.diagnostics.push(diag);
        }
        if target_to_rename != name && self.nodes.contains_key(&target_to_rename) {
            self.apply_generator_node_rename(&target_to_rename, name, node_id, &root_id);
        } else if !self.nodes.contains_key(name) {
            self.nodes.insert(
                name.to_string(),
                AudioNodeConfig {
                    id: name.to_string(),
                    module_type: MODULE_POLY_SYNTH.to_string(),
                    params: HashMap::new(),
                },
            );
            self.connect_audio_nodes(name, NODE_OUT);
        }
        let binding_id = if has_inline_fx_chain && self.nodes.contains_key(node_id) {
            node_id.to_string()
        } else {
            let chain_tail = routing_graph::find_chain_tail(name, &self.nodes, &self.connections);
            if chain_tail != name
                && !chain_tail.ends_with(AUTO_FILTER_SUFFIX)
                && self.nodes.contains_key(&chain_tail)
            {
                chain_tail
            } else {
                name.to_string()
            }
        };
        self.wire_referenced_stems(name);
        env.set(binding_name.to_string(), RuntimeValue::NodeRef(binding_id));
    }

    pub(crate) fn insert_evaluated_decl_param(
        &mut self,
        mod_type: &str,
        name: &str,
        k: &str,
        v: &Expression,
        params: &mut HashMap<String, serde_json::Value>,
        env: &mut Environment,
    ) {
        let k = crate::evaluator::positional_args::resolve_reverb_time_decay_key(mod_type, k, v);
        let conn_start = self.connections.len();
        let raw_val = self.eval_node_param_with_inline_modulation(mod_type, name, k, v, env);
        if mod_type == crate::types::constants::MODULE_POLY_SYNTH
            && matches!(k.to_ascii_lowercase().as_str(), "drive" | "drv")
            && self.connections.len() > conn_start
        {
            let srcs: Vec<serde_json::Value> = self.connections[conn_start..]
                .iter()
                .filter(|c| c.is_modulation)
                .map(|c| serde_json::Value::String(c.source_id.clone()))
                .collect();
            if !srcs.is_empty() {
                params.insert(
                    crate::evaluator::statements::preset_overrides::PARAM_DRIVE_MOD_SOURCES
                        .to_string(),
                    serde_json::Value::Array(srcs),
                );
            }
        }
        let val = crate::evaluator::positional_args::apply_drum_pitch_unit_hint(
            mod_type, k, v, raw_val, params,
        );
        routing_graph::insert_normalized_node_param(
            mod_type,
            k,
            val,
            matches!(v, Expression::NoteLiteral { .. }),
            params,
        );
    }

    #[must_use]
    fn resolve_ctor_filter_family_and_tag(
        node_id: &str,
        ctor_name: Option<&str>,
        canonical: &str,
        params: &HashMap<String, serde_json::Value>,
    ) -> (
        crate::audio_engine_bridge::FilterResponseFamily,
        Option<String>,
    ) {
        const KEY_FILTER_TYPE: &str = "filter_type";
        const KEY_MODE: &str = "mode";
        let existing_ft = params
            .get(KEY_FILTER_TYPE)
            .and_then(serde_json::Value::as_f64);
        let hint_family = ctor_name.map_or(
            crate::audio_engine_bridge::FilterResponseFamily::Unspecified,
            crate::audio_engine_bridge::FilterResponseFamily::from_stage_name,
        );
        let family = if hint_family == crate::audio_engine_bridge::FilterResponseFamily::Unspecified
        {
            crate::audio_engine_bridge::FilterResponseFamily::from_module_and_params(
                canonical,
                existing_ft,
                Some(node_id),
            )
        } else {
            hint_family
        };
        let raw_type_tag =
            crate::audio_engine_bridge::instrument_params::is_filter_topology_module(canonical)
                .then(|| {
                    params
                        .get(PARAM_TYPE)
                        .and_then(serde_json::Value::as_str)
                        .or_else(|| params.get(KEY_MODE).and_then(serde_json::Value::as_str))
                        .or_else(|| {
                            params
                                .get(KEY_FILTER_TYPE)
                                .and_then(serde_json::Value::as_str)
                        })
                        .map(str::to_string)
                })
                .flatten();
        (family, raw_type_tag)
    }

    pub(crate) fn finalize_constructor_filter_topology(
        &mut self,
        node_id: &str,
        ctor_name: Option<&str>,
        conn_start: usize,
        canonical: &mut String,
        params: &mut HashMap<String, serde_json::Value>,
    ) {
        const KEY_FILTER_TYPE: &str = "filter_type";
        const KEY_MODE: &str = "mode";
        const KEY_DRV: &str = "drv";
        const KEY_Q: &str = "q";
        const MODULE_ZDF_FILTER: &str = "ZdfFilter";
        const FILTER_ID_HP24: f32 = 1.0;
        const FILTER_ID_BP: f32 = 2.0;
        const FILTER_ID_NOTCH: f32 = 3.0;

        let safe_start = conn_start.min(self.connections.len());
        let (family, raw_type_tag) =
            Self::resolve_ctor_filter_family_and_tag(node_id, ctor_name, canonical, params);
        if let Some(ref tag) = raw_type_tag
            && let Some((target_mod, fid)) =
                crate::audio_engine_bridge::resolve_filter_topology_with_family(
                    canonical, family, tag,
                )
        {
            *canonical = target_mod.to_string();
            params.insert(KEY_FILTER_TYPE.to_string(), serde_json::Value::from(fid));
            params.remove(PARAM_TYPE);
            params.remove(KEY_MODE);
        } else if matches!(
            canonical.as_str(),
            crate::types::constants::MODULE_LOW_PASS | crate::types::constants::MODULE_HIGH_PASS
        ) && (params.contains_key(PARAM_DRIVE)
            || params.contains_key(KEY_DRV)
            || self.connections[safe_start..].iter().any(|c| {
                c.is_modulation
                    && c.target_id == node_id
                    && c.target_param.as_deref().is_some_and(|tp| {
                        tp.eq_ignore_ascii_case(KEY_DRV) || tp.eq_ignore_ascii_case(PARAM_DRIVE)
                    })
            }))
        {
            let is_hp = *canonical == crate::types::constants::MODULE_HIGH_PASS
                || family == crate::audio_engine_bridge::FilterResponseFamily::HighPass;
            *canonical = MODULE_LADDER_FILTER.to_string();
            if is_hp {
                params
                    .entry(KEY_FILTER_TYPE.to_string())
                    .or_insert_with(|| serde_json::Value::from(FILTER_ID_HP24));
            }
        }
        match family {
            crate::audio_engine_bridge::FilterResponseFamily::BandPass => {
                params
                    .entry(KEY_FILTER_TYPE.to_string())
                    .or_insert_with(|| serde_json::Value::from(FILTER_ID_BP));
            }
            crate::audio_engine_bridge::FilterResponseFamily::Notch => {
                params
                    .entry(KEY_FILTER_TYPE.to_string())
                    .or_insert_with(|| serde_json::Value::from(FILTER_ID_NOTCH));
            }
            _ => {}
        }
        if *canonical == MODULE_LADDER_FILTER || *canonical == MODULE_ZDF_FILTER {
            if let Some(drv_val) = params.remove(KEY_DRV) {
                params.entry(PARAM_DRIVE.to_string()).or_insert(drv_val);
            }
            if let Some(q_val) = params.remove(KEY_Q)
                && !params.contains_key(PARAM_RESONANCE)
                && !params.contains_key(PARAM_RES)
            {
                params.insert(PARAM_RESONANCE.to_string(), q_val);
            }
            for conn in &mut self.connections[safe_start..] {
                if conn.is_modulation
                    && conn.target_id == node_id
                    && let Some(ref tp) = conn.target_param
                {
                    if tp.eq_ignore_ascii_case(KEY_DRV) {
                        conn.target_param = Some(PARAM_DRIVE.to_string());
                    } else if tp.eq_ignore_ascii_case(KEY_Q) {
                        conn.target_param = Some(PARAM_RESONANCE.to_string());
                    }
                }
            }
        }
    }

    pub(crate) fn finalize_anonymous_constructor_filter_topology(
        &mut self,
        node_id: &mut String,
        (ctor_name, ctor_idx, conn_start): (&str, usize, usize),
        canonical: &mut String,
        params: &mut HashMap<String, serde_json::Value>,
    ) {
        let orig_canonical = canonical.clone();
        self.finalize_constructor_filter_topology(
            node_id,
            Some(ctor_name),
            conn_start,
            canonical,
            params,
        );
        if *canonical != orig_canonical {
            let new_id = format!("{}_{ctor_idx}", canonical.to_ascii_lowercase());
            let old_id = core::mem::replace(node_id, new_id);
            let safe_start = conn_start.min(self.connections.len());
            for conn in &mut self.connections[safe_start..] {
                if conn.target_id == old_id {
                    conn.target_id.clone_from(node_id);
                }
                if conn.source_id == old_id {
                    conn.source_id.clone_from(node_id);
                }
            }
            self.retarget_events(&old_id, node_id);
        }
    }
}
