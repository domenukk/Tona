//! Chain-stage and parameter-owner resolution for `track.name` references (SPEC §9).

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use hashbrown::HashMap;

use super::{Environment, Evaluator, Expression, RuntimeValue};

/// Maximum audio hops walked upstream when looking for a filter that owns `cutoff` / `res`.
const FILTER_SEARCH_MAX_HOPS: usize = 10;
/// Maximum audio hops walked upstream when looking for a chain device or parameter owner.
const STAGE_SEARCH_MAX_HOPS: usize = 12;
/// Registry categories that are pure control/pattern sources rather than inline audio chain stages.
const NON_CHAIN_STAGE_CATEGORIES: &[&str] = &["modulator", "sequencer"];
/// Separator between a device name and its 1-based position in the chain (`eq#2`).
const STAGE_INDEX_SEPARATOR: char = '#';
/// Default `Tona` ladder-filter drive (`0.0`, which translates to `UNITY_LADDER_DRIVE = 1.0`).
const DEFAULT_LADDER_DRIVE_TONA: f64 = 0.0;

#[must_use]
pub fn is_external_plugin_stage_alias(name_lower: &str) -> bool {
    matches!(
        name_lower,
        "vst3"
            | "vst"
            | "sandboxedvst3"
            | "sandboxed_vst3"
            | "vst3_plugin"
            | "vst3plugin"
            | "audiounit"
            | "audio_unit"
            | "au_plugin"
            | "auplugin"
            | "clap_plugin"
            | "clapplugin"
            | "clap_host"
            | "plugin"
            | "external_plugin"
            | "externalplugin"
    )
}

/// Splits `eq#2` into (`eq`, `Some(2)`) and `eq` into (`eq`, `None`). A malformed position
/// (`eq#x`) is not a stage selector and yields `None`.
fn split_stage_selector(selector: &str) -> Option<(&str, Option<usize>)> {
    match selector.trim().split_once(STAGE_INDEX_SEPARATOR) {
        Some((base, index)) => match index.trim().parse::<usize>() {
            Ok(position) if position >= 1 => Some((base.trim(), Some(position))),
            Ok(_) => None,
            Err(error) => {
                tracing::debug!(selector, %error, "malformed chain stage position");
                None
            }
        },
        None => Some((selector.trim(), None)),
    }
}

#[must_use]
fn configured_filter_type_id(node: &crate::types::AudioNodeConfig) -> Option<f64> {
    let n_canon = crate::audio_engine_bridge::resolve_canonical_module(&node.module_type);
    let family = crate::audio_engine_bridge::FilterResponseFamily::from_module_and_params(
        &n_canon,
        None,
        Some(&node.id),
    );
    for key in ["filter_type", "type", "mode"] {
        if let Some(val) = node.params.get(key) {
            if let Some(num) = val.as_f64() {
                return Some(num);
            }
            if let Some(s) = val.as_str()
                && let Some(fid) = crate::audio_engine_bridge::resolve_filter_topology_with_family(
                    &n_canon, family, s,
                )
                .map(|(_, id)| id)
                .or_else(|| crate::audio_engine_bridge::instrument_params::encode_filter_type_id(s))
            {
                return Some(f64::from(fid));
            }
        }
    }
    None
}

#[must_use]
fn node_matches_stage_selector(
    node: &crate::types::AudioNodeConfig,
    stage_lower: &str,
    target_canon: &str,
) -> bool {
    const FT_HP: f64 = 1.0;
    const FT_BP: f64 = 2.0;
    const FT_NOTCH: f64 = 3.0;
    const FT_KORG35_HP: f64 = 7.0;
    const FT_TOL: f64 = 0.5;
    let eq_ft = |ft: Option<f64>, target: f64| ft.is_some_and(|v| (v - target).abs() < FT_TOL);

    let n_canon = crate::audio_engine_bridge::resolve_canonical_module(&node.module_type);
    let ft = configured_filter_type_id(node);
    match stage_lower {
        "lpf" | "lowpass" | "low_pass" => match n_canon.as_str() {
            "LowPass" => true,
            "LadderFilter" => !eq_ft(ft, FT_HP) && !eq_ft(ft, FT_BP) && !eq_ft(ft, FT_NOTCH),
            "ZdfFilter" => {
                !eq_ft(ft, FT_HP)
                    && !eq_ft(ft, FT_BP)
                    && !eq_ft(ft, FT_NOTCH)
                    && !eq_ft(ft, FT_KORG35_HP)
            }
            _ => false,
        },
        "hpf" | "highpass" | "high_pass" => match n_canon.as_str() {
            "HighPass" => true,
            "LadderFilter" => eq_ft(ft, FT_HP),
            "ZdfFilter" => eq_ft(ft, FT_HP) || eq_ft(ft, FT_KORG35_HP),
            _ => false,
        },
        "bpf" | "bandpass" | "band_pass" => match n_canon.as_str() {
            "BandPass" => true,
            "LadderFilter" | "ZdfFilter" => eq_ft(ft, FT_BP),
            _ => false,
        },
        "notch" | "bandreject" | "band_reject" | "brf" => match n_canon.as_str() {
            "BandReject" => true,
            "LadderFilter" | "ZdfFilter" => eq_ft(ft, FT_NOTCH),
            _ => false,
        },
        "plugin" | "external_plugin" | "externalplugin" => matches!(
            n_canon.as_str(),
            crate::types::constants::MODULE_VST3 | crate::types::constants::MODULE_CLAP
        ),
        "vst3" | "vst" | "sandboxedvst3" | "sandboxed_vst3" | "vst3_plugin" | "vst3plugin"
        | "audiounit" | "audio_unit" | "au_plugin" | "auplugin" => {
            n_canon == crate::types::constants::MODULE_VST3
        }
        "clap_plugin" | "clapplugin" | "clap_host" => {
            n_canon == crate::types::constants::MODULE_CLAP
        }
        _ => n_canon.eq_ignore_ascii_case(target_canon),
    }
}

impl Evaluator {
    /// Given a target node ID, find the nearest node in its effect chain that
    /// has a `cutoff` parameter (i.e., is a filter node). Walks backwards through
    /// audio connections from the target. Returns the original target if no filter found.
    pub(crate) fn find_filter_in_chain(&self, target_id: &str) -> String {
        // Check if the target itself is a filter
        if let Some(node) = self.nodes.get(target_id)
            && Self::is_filter_or_synth_node(&node.module_type)
        {
            return target_id.to_string();
        }
        // Walk backwards through audio connections to find a filter
        let mut current = target_id.to_string();
        for _ in 0..FILTER_SEARCH_MAX_HOPS {
            let source = self
                .connections
                .iter()
                .find(|c| c.target_id == current && !c.is_modulation && c.target_param.is_none())
                .map(|c| c.source_id.clone());
            match source {
                Some(src) => {
                    if let Some(node) = self.nodes.get(&src)
                        && Self::is_filter_or_synth_node(&node.module_type)
                    {
                        return src;
                    }
                    current = src;
                }
                None => break,
            }
        }
        // Fallback: return original target
        target_id.to_string()
    }

    /// True when `tail_id` is the root generator itself or an inline chain stage synthesized for
    /// that chain (`{base}_{stage}_{counter}` or `{root_id}_filter`), rather than a standalone
    /// user-declared node wired with `>`.
    fn is_inline_chain_stage(tail_id: &str, root_id: &str) -> bool {
        tail_id == root_id
            || tail_id == format!("{root_id}_filter")
            || tail_id.rsplit_once('_').is_some_and(|(_, suffix)| {
                !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit())
            })
    }

    /// Resolves the node a track-level filter parameter (`lead.cutoff`, `noise.res`) addresses.
    /// SPEC §9: `track.param` is the track SOURCE's parameter, so a source that owns it (a synth
    /// or `Sample(cutoff:)`) keeps it even behind chain devices; only a source without it
    /// (`Noise().lpf(2.khz)`) resolves to the nearest filter device in its chain. A specific
    /// device is always reachable as `track.lpf.cutoff`.
    #[must_use]
    fn resolve_filter_param_node(&self, tail_id: &str, param_lower: &str) -> String {
        let effective_param = if param_lower == crate::types::constants::PARAM_LPF {
            crate::types::constants::PARAM_CUTOFF
        } else {
            param_lower
        };
        let root_id = crate::evaluator::routing_graph::find_root_generator(
            tail_id,
            &self.nodes,
            &self.connections,
        );
        if !Self::is_inline_chain_stage(tail_id, &root_id)
            && self.node_declares_param(tail_id, effective_param)
        {
            return tail_id.to_string();
        }
        let root_is_sampler = self.nodes.get(&root_id).is_some_and(|n| {
            crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
                == crate::types::constants::MODULE_SAMPLER
        });
        if !root_is_sampler && self.node_declares_param(&root_id, effective_param) {
            root_id
        } else {
            let chain_filter = self.find_filter_in_chain(tail_id);
            if chain_filter != tail_id
                || self
                    .nodes
                    .get(&chain_filter)
                    .is_some_and(|n| Self::is_filter_or_synth_node(&n.module_type))
            {
                chain_filter
            } else {
                root_id
            }
        }
    }

    #[must_use]
    fn is_lowpass_module_node(&self, node_id: &str) -> bool {
        self.nodes.get(node_id).is_some_and(|n| {
            crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
                == crate::types::constants::MODULE_LOW_PASS
        })
    }

    pub(crate) fn promote_lowpass_node_to_ladder(&mut self, node_id: &str) {
        if !self.is_lowpass_module_node(node_id) {
            return;
        }
        if let Some(node) = self.nodes.get_mut(node_id) {
            node.module_type = crate::types::constants::MODULE_LADDER_FILTER.to_string();
            node.params
                .entry(crate::evaluator::constants::PARAM_DRIVE.to_string())
                .or_insert_with(|| serde_json::Value::from(DEFAULT_LADDER_DRIVE_TONA));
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

    pub(crate) fn promote_chain_lowpass_to_ladder_for_drive(
        &mut self,
        tail_id: &str,
    ) -> Option<String> {
        let drive_param = crate::evaluator::constants::PARAM_DRIVE;
        if self.node_declares_param(tail_id, drive_param) {
            return None;
        }
        let root_id = crate::evaluator::routing_graph::find_root_generator(
            tail_id,
            &self.nodes,
            &self.connections,
        );
        let root_is_sampler = self.nodes.get(&root_id).is_some_and(|n| {
            crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
                == crate::types::constants::MODULE_SAMPLER
        });
        if !root_is_sampler && self.node_declares_param(&root_id, drive_param) {
            return None;
        }
        let auto_filter_id = format!("{root_id}{}", crate::evaluator::AUTO_FILTER_SUFFIX);
        if self.nodes.contains_key(&auto_filter_id) {
            return None;
        }
        let chain_filter = self.find_filter_in_chain(tail_id);
        if self.is_lowpass_module_node(&chain_filter) {
            self.promote_lowpass_node_to_ladder(&chain_filter);
            return Some(chain_filter);
        }
        None
    }

    pub(crate) fn promote_target_chain_lowpass_for_drive_lock(&mut self, target_id: &str) {
        let chain_tail = crate::evaluator::routing_graph::find_chain_tail(
            target_id,
            &self.nodes,
            &self.connections,
        );
        let _promoted = self.promote_chain_lowpass_to_ladder_for_drive(&chain_tail);
    }

    #[must_use]
    pub(crate) fn resolve_sampler_or_drive_companion_target(
        &self,
        cur_node_id: &str,
        cand: &str,
        lookup_param: &str,
    ) -> String {
        let root_id = crate::evaluator::routing_graph::find_root_generator(
            cur_node_id,
            &self.nodes,
            &self.connections,
        );
        let root_is_sampler = self.nodes.get(&root_id).is_some_and(|n| {
            crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
                == crate::types::constants::MODULE_SAMPLER
        });
        let af_id = format!("{root_id}{}", crate::evaluator::AUTO_FILTER_SUFFIX);
        if !self.nodes.contains_key(&af_id) {
            if root_is_sampler && cand == root_id {
                if matches!(
                    lookup_param,
                    crate::types::constants::PARAM_CUTOFF
                        | crate::types::constants::PARAM_RESONANCE
                ) {
                    let chain_filter = self.find_filter_in_chain(cur_node_id);
                    if chain_filter != cur_node_id
                        || self
                            .nodes
                            .get(&chain_filter)
                            .is_some_and(|n| Self::is_filter_or_synth_node(&n.module_type))
                    {
                        return chain_filter;
                    }
                } else if lookup_param
                    .eq_ignore_ascii_case(crate::evaluator::constants::PARAM_DRIVE)
                {
                    let drv_node = self.resolve_drive_param_node(cur_node_id);
                    if drv_node != cur_node_id || self.node_declares_param(&drv_node, lookup_param)
                    {
                        return drv_node;
                    }
                }
            }
            return cand.to_string();
        }
        if root_is_sampler
            && cand == root_id
            && matches!(
                lookup_param,
                crate::types::constants::PARAM_CUTOFF
                    | crate::types::constants::PARAM_RESONANCE
                    | crate::evaluator::constants::PARAM_DRIVE
            )
        {
            return af_id;
        }
        let cand_owns_param = self.nodes.get(cand).is_some_and(|n| {
            let canon = crate::audio_engine_bridge::resolve_canonical_module(&n.module_type);
            crate::audio_engine_bridge::resolve_automatable_parameter(&canon, lookup_param)
                .is_some()
        });
        if lookup_param.eq_ignore_ascii_case(crate::evaluator::constants::PARAM_DRIVE)
            && !cand_owns_param
        {
            return af_id;
        }
        cand.to_string()
    }

    /// Resolves `track.drive` / `track.drv` on an inline FX chain while preserving FX-tail
    /// `drive` ownership when `tail_id` itself declares `drive` (`Distortion`, `Saturation`,
    /// `LadderFilter`, `ZdfFilter`).
    #[must_use]
    pub(crate) fn resolve_drive_param_node(&self, tail_id: &str) -> String {
        let drive_param = crate::evaluator::constants::PARAM_DRIVE;
        if !tail_id.ends_with(crate::evaluator::AUTO_FILTER_SUFFIX)
            && self.node_declares_param(tail_id, drive_param)
        {
            return tail_id.to_string();
        }
        let root_id = crate::evaluator::routing_graph::find_root_generator(
            tail_id,
            &self.nodes,
            &self.connections,
        );
        let root_is_sampler = self.nodes.get(&root_id).is_some_and(|n| {
            crate::audio_engine_bridge::resolve_canonical_module(&n.module_type)
                == crate::types::constants::MODULE_SAMPLER
        });
        if !root_is_sampler && self.node_declares_param(&root_id, drive_param) {
            return root_id;
        }
        let auto_filter_id = format!("{root_id}{}", crate::evaluator::AUTO_FILTER_SUFFIX);
        if self.nodes.contains_key(&auto_filter_id) {
            return auto_filter_id;
        }
        let chain_filter = self.find_filter_in_chain(tail_id);
        if self.node_declares_param(&chain_filter, drive_param)
            || self.is_lowpass_module_node(&chain_filter)
        {
            return chain_filter;
        }
        tail_id.to_string()
    }

    /// True when the registry module behind `node_id` declares `param` (aliases resolved).
    #[must_use]
    pub(crate) fn node_declares_param(&self, node_id: &str, param: &str) -> bool {
        let Some(node) = self.nodes.get(node_id) else {
            return false;
        };
        let registry = crate::audio_engine_bridge::module_registry();
        let canonical = crate::audio_engine_bridge::resolve_canonical_module(&node.module_type);
        let resolved_param = registry.resolve_parameter_name(&canonical, param);
        registry
            .get_valid_parameters(&canonical)
            .contains(&resolved_param)
    }

    /// True when `node_id` declares `param` without crossing onto a differently-named parameter
    /// when `param` itself is the canonical name of a chain-device module (e.g. `Saturation`).
    fn node_declares_setter_param(&self, node_id: &str, param: &str) -> bool {
        let Some(node) = self.nodes.get(node_id) else {
            return false;
        };
        let registry = crate::audio_engine_bridge::module_registry();
        let canonical = crate::audio_engine_bridge::resolve_canonical_module(&node.module_type);
        if crate::audio_engine_bridge::instrument_params::is_filter_topology_module(&canonical)
            && matches!(
                param.trim().to_ascii_lowercase().as_str(),
                "type" | "filter_type" | "mode"
            )
        {
            return true;
        }
        let resolved_param = registry.resolve_parameter_name(&canonical, param);
        if Self::is_chain_stage_selector(param) && !resolved_param.eq_ignore_ascii_case(param) {
            return false;
        }
        registry
            .get_valid_parameters(&canonical)
            .contains(&resolved_param)
    }

    /// True when `node.method(value)` is a scalar or step-sequenced setter for a parameter the
    /// node itself (or the root generator of its inline chain) declares, e.g. `kick.punch(0.9)` /
    /// `kick.punch [0.4 0.9 0.5 1]` / `lead.lpf.type [#svf #ladder #diode #sallen_key]`.
    pub(crate) fn is_declared_param_setter_call(
        &self,
        object: &Expression,
        target_id: &str,
        method_lower: &str,
        args: &[Expression],
        named_args: Option<&HashMap<String, Expression>>,
    ) -> bool {
        if args.len() != 1
            || named_args.is_some_and(|named| !named.is_empty())
            || crate::parser::is_pattern_setter_method(method_lower)
            || matches!(
                method_lower,
                "step"
                    | "steps"
                    | "pattern"
                    | "arp"
                    | "follow"
                    | "riff"
                    | "stab"
                    | "slice"
                    | "chop"
                    | "slice_to_drum_rack"
            )
        {
            return false;
        }
        let root_id = crate::evaluator::routing_graph::find_root_generator(
            target_id,
            &self.nodes,
            &self.connections,
        );
        if self.is_drum_machine_node(&root_id)
            && (crate::audio_engine_bridge::drum_params::is_known_drum_voice(method_lower)
                || crate::theory::drum_voice_note(method_lower).is_some())
        {
            return false;
        }
        if self.node_declares_setter_param(target_id, method_lower) {
            return true;
        }
        !matches!(object, Expression::MemberAccess { .. })
            && self.node_declares_setter_param(&root_id, method_lower)
    }

    /// True when `name` (optionally `name#n`) names a chain device: any registered non-generator,
    /// non-modulator/sequencer module in `ModuleRegistry`, or an inline external plugin stage.
    pub(crate) fn is_chain_stage_selector(name: &str) -> bool {
        let Some((base, _)) = split_stage_selector(name) else {
            return false;
        };
        let lower = base.to_ascii_lowercase();
        if is_external_plugin_stage_alias(&lower) {
            return true;
        }
        let registry = crate::audio_engine_bridge::module_registry();
        let canonical = crate::audio_engine_bridge::resolve_canonical_module(base);
        !registry.is_generator(&canonical)
            && registry
                .get_category(&canonical)
                .is_some_and(|category| !NON_CHAIN_STAGE_CATEGORIES.contains(&category))
    }

    /// Resolves `track.name` (SPEC §9). The name is a PARAMETER when the track's source or any
    /// device in its chain declares it (`lead.pan`, `pad.drive`); otherwise it names a chain
    /// device (`keys.ladder`). `track.name#n` always addresses the n-th device of that kind.
    pub(crate) fn find_stage_in_chain(&self, tail_id: &str, stage_name: &str) -> Option<String> {
        let (base, index) = split_stage_selector(stage_name)?;
        if index.is_none() && self.chain_declares_param(tail_id, base) {
            return None;
        }
        self.find_device_in_chain(tail_id, stage_name)
    }

    /// True when the node at `tail_id` or any node upstream of it (audio connections only)
    /// declares `param`.
    fn chain_declares_param(&self, tail_id: &str, param: &str) -> bool {
        let mut current = tail_id.to_string();
        for _ in 0..STAGE_SEARCH_MAX_HOPS {
            if self.node_declares_param(&current, param) {
                return true;
            }
            match self.audio_source_of(&current) {
                Some(source) => current = source,
                None => return false,
            }
        }
        false
    }

    /// The node feeding `node_id` through a (non-modulation) audio connection.
    fn audio_source_of(&self, node_id: &str) -> Option<String> {
        self.connections
            .iter()
            .find(|c| c.target_id == node_id && !c.is_modulation && c.target_param.is_none())
            .map(|c| c.source_id.clone())
    }

    /// Resolves the object of a nested member path (`keys.delay` in `keys.delay.time`) as a
    /// chain device: every segment of a path except the last names a device (SPEC §9). Returns
    /// `None` when `object` is not a `binding.device[.device…]` path, so the caller evaluates it
    /// normally.
    pub(crate) fn resolve_device_path(
        &self,
        object: &Expression,
        env: &Environment,
    ) -> Option<String> {
        let Expression::MemberAccess {
            object: parent,
            property,
            ..
        } = object
        else {
            return None;
        };
        let parent_id = match parent.as_ref() {
            Expression::Identifier { name, .. } => match env.get(name) {
                Some(RuntimeValue::NodeRef(id)) => {
                    if self.nodes.contains_key(id) {
                        id.clone()
                    } else if self.nodes.contains_key(name.as_str()) {
                        crate::evaluator::routing_graph::find_chain_tail(
                            name.as_str(),
                            &self.nodes,
                            &self.connections,
                        )
                    } else {
                        id.clone()
                    }
                }
                _ => return None,
            },
            nested => self.resolve_device_path(nested, env)?,
        };
        self.find_device_in_chain(&parent_id, property)
    }

    /// Ensures an inline FX stage synthesized under an anonymous generator ID (`saw_1_lpf_2`)
    /// carries its declared track root prefix (`lead_lpf_2`) when automated.
    pub(crate) fn ensure_named_inline_stage_id(&mut self, stage_id: &str) -> String {
        let root_id = crate::evaluator::routing_graph::find_root_generator(
            stage_id,
            &self.nodes,
            &self.connections,
        );
        let root_prefix = format!("{root_id}_");
        if stage_id == root_id
            || stage_id.starts_with(&root_prefix)
            || !Self::is_inline_chain_stage(stage_id, &root_id)
        {
            return stage_id.to_string();
        }
        let Some((before_num, num)) = stage_id.rsplit_once('_') else {
            return stage_id.to_string();
        };
        if num.is_empty() || !num.chars().all(|c| c.is_ascii_digit()) {
            return stage_id.to_string();
        }
        let stage_name = before_num.rsplit_once('_').map_or(before_num, |(_, s)| s);
        let new_id = format!("{root_id}_{stage_name}_{num}");
        if self.nodes.contains_key(&new_id) {
            return stage_id.to_string();
        }
        let Some(mut cfg) = self.nodes.remove(stage_id) else {
            return stage_id.to_string();
        };
        cfg.id.clone_from(&new_id);
        self.nodes.insert(new_id.clone(), cfg);
        if self.explicitly_routed_sources.remove(stage_id) {
            self.explicitly_routed_sources.insert(new_id.clone());
        }
        for conn in &mut self.connections {
            if conn.source_id == stage_id {
                conn.source_id.clone_from(&new_id);
            }
            if conn.target_id == stage_id {
                conn.target_id.clone_from(&new_id);
            }
        }
        for ev in &mut self.events {
            if ev.target_id == stage_id {
                ev.target_id.clone_from(&new_id);
            }
        }
        new_id
    }

    /// Finds the chain device `stage_name` (`ladder`, `compress`, `eq#2`) by walking backwards
    /// through the audio chain from `tail_id`. Unlike [`Self::find_stage_in_chain`] the name is
    /// never read as a parameter: use it where the position already implies a device
    /// (`track.delay.time`, internal device lookups).
    pub(crate) fn find_device_in_chain(&self, tail_id: &str, stage_name: &str) -> Option<String> {
        if !Self::is_chain_stage_selector(stage_name) {
            return None;
        }
        let (base, index) = split_stage_selector(stage_name)?;
        let stage_lower = base.to_ascii_lowercase();
        let target_canon = crate::audio_engine_bridge::resolve_canonical_module(&stage_lower);
        let has_upstream = self.audio_source_of(tail_id).is_some();
        let tag_mid = format!("_{stage_lower}_");
        let tag_end = format!("_{stage_lower}");
        let mut matches = Vec::new();
        let mut auto_filter_fallback = None;
        let mut current = tail_id.to_string();
        for hop in 0..STAGE_SEARCH_MAX_HOPS {
            if current
                .contains(crate::evaluator::expressions::voice_and_resample::VOICE_POST_GAIN_TAG)
            {
                match self.audio_source_of(&current) {
                    Some(source) => {
                        current = source;
                        continue;
                    }
                    None => break,
                }
            }
            let is_auto_filter = current.ends_with(crate::evaluator::AUTO_FILTER_SUFFIX);
            let id_without_counter = current.trim_end_matches(|c: char| c.is_ascii_digit());
            let matches_id = id_without_counter.ends_with(&tag_mid) || current.ends_with(&tag_end);
            let matches_mod = self
                .nodes
                .get(&current)
                .is_some_and(|n| node_matches_stage_selector(n, &stage_lower, &target_canon));
            if matches_id || (matches_mod && (hop > 0 || has_upstream)) {
                if is_auto_filter {
                    if auto_filter_fallback.is_none() {
                        auto_filter_fallback = Some(current.clone());
                    }
                } else {
                    matches.push(current.clone());
                }
            }
            match self.audio_source_of(&current) {
                Some(source) => current = source,
                None => break,
            }
        }
        if let Some(position) = index {
            if position == 0 {
                return None;
            }
            matches.reverse();
            matches.get(position - 1).cloned()
        } else {
            matches.into_iter().next().or(auto_filter_fallback)
        }
    }

    /// Resolves the node a `binding.param` reference targets. A binding that names the node
    /// itself (`let fx = RingModulator { .. }`, then `fx.pitch`) or an explicit device stage
    /// (`keys.ladder.res`) addresses that node literally; only bare bindings to an inline chain
    /// tail (`let keys = PolySynth { .. }.reverb()`, then `keys.pitch`) are redirected to the
    /// chain stage owning the parameter.
    pub(crate) fn resolve_member_param_node(
        &mut self,
        binding: &Expression,
        node_id: &str,
        param_name: &str,
    ) -> String {
        let is_drive_alias = matches!(
            param_name.trim().to_ascii_lowercase().as_str(),
            "drive" | "drv"
        );
        let addresses_specific_node = match binding {
            Expression::Identifier { name, .. } => name.as_str() == node_id,
            Expression::MemberAccess { .. } => true,
            _ => false,
        };
        if addresses_specific_node {
            if is_drive_alias && matches!(binding, Expression::MemberAccess { .. }) {
                self.promote_lowpass_node_to_ladder(node_id);
            }
            if !self.is_drum_machine_node(node_id)
                && (crate::audio_engine_bridge::drum_params::is_known_drum_voice(param_name)
                    || crate::audio_engine_bridge::drum_params::is_drum_subpad_or_pad_param(
                        param_name,
                    ))
            {
                let root_id = crate::evaluator::routing_graph::find_root_generator(
                    node_id,
                    &self.nodes,
                    &self.connections,
                );
                if self.is_drum_machine_node(&root_id) {
                    return root_id;
                }
            }
            if matches!(
                param_name.trim().to_ascii_lowercase().as_str(),
                "gain" | "vol" | "volume" | "level"
            ) && let Some(voice_gain_id) = self.find_voice_post_gain_node(node_id)
            {
                return voice_gain_id;
            }
            node_id.to_string()
        } else {
            if is_drive_alias
                && let Some(promoted) = self.promote_chain_lowpass_to_ladder_for_drive(node_id)
            {
                return promoted;
            }
            self.resolve_chain_param_node(node_id, param_name)
        }
    }

    /// Resolves the specific node in `tail_id`'s chain that owns `param_name` when `tail_id` is
    /// an inline FX chain tail (e.g. `noise.cutoff` targets the chain's `LowPass` device, and
    /// `kick.decay` targets the root `DrumMachine` generator).
    pub(crate) fn resolve_chain_param_node(&self, tail_id: &str, param_name: &str) -> String {
        let p_lower = param_name.trim().to_ascii_lowercase();
        if matches!(
            p_lower.as_str(),
            "cutoff" | "cut" | "lpf" | "res" | "resonance"
        ) {
            return self.resolve_filter_param_node(tail_id, &p_lower);
        }
        if matches!(p_lower.as_str(), "drive" | "drv") {
            return self.resolve_drive_param_node(tail_id);
        }
        if matches!(
            p_lower.as_str(),
            "decay"
                | "dec"
                | "attack"
                | "att"
                | "sustain"
                | "sus"
                | "release"
                | "rel"
                | "pitch"
                | "detune"
                | "timbre"
                | "morph"
                | "wave"
                | "waveform"
                | "unison"
                | "spread"
                | "sub"
                | "snap"
                | "punch"
                | "gain"
                | "vol"
                | "volume"
                | "level"
                | "pan"
        ) {
            let root_id = crate::evaluator::routing_graph::find_root_generator(
                tail_id,
                &self.nodes,
                &self.connections,
            );
            if !Self::is_inline_chain_stage(tail_id, &root_id)
                && self.node_declares_param(tail_id, &p_lower)
            {
                return tail_id.to_string();
            }
            if matches!(p_lower.as_str(), "gain" | "vol" | "volume" | "level")
                && let Some(voice_gain_id) = self.find_voice_post_gain_node(&root_id)
            {
                return voice_gain_id;
            }
            if self.node_declares_param(&root_id, &p_lower) {
                return root_id;
            }
            if self.node_declares_param(tail_id, &p_lower) {
                return tail_id.to_string();
            }
            return root_id;
        }
        let root_id = crate::evaluator::routing_graph::find_root_generator(
            tail_id,
            &self.nodes,
            &self.connections,
        );
        if (crate::audio_engine_bridge::drum_params::is_known_drum_voice(&p_lower)
            || crate::audio_engine_bridge::drum_params::is_drum_subpad_or_pad_param(&p_lower))
            && self.is_drum_machine_node(&root_id)
        {
            return root_id;
        }
        if !self.node_declares_param(tail_id, &p_lower)
            && self.node_declares_setter_param(&root_id, &p_lower)
        {
            return root_id;
        }
        tail_id.to_string()
    }

    #[must_use]
    fn resolve_drum_fallback_pad_and_kind(
        node_params: &HashMap<String, serde_json::Value>,
        trimmed: &str,
    ) -> Option<(usize, &'static str)> {
        if let Some(parsed) =
            crate::audio_engine_bridge::drum_params::parse_drum_pad_index_and_kind(trimmed)
        {
            return Some(parsed);
        }
        if trimmed.eq_ignore_ascii_case(crate::types::constants::PARAM_DECAY)
            || trimmed.eq_ignore_ascii_case(crate::types::constants::PARAM_DEC)
        {
            let voice = node_params
                .get(crate::types::constants::PARAM_TYPE)
                .or_else(|| node_params.get("drum_type"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or(crate::evaluator::DEFAULT_DRUM_VOICE);
            return Some((
                crate::audio_engine_bridge::drum_params::drum_type_to_pad_index(voice),
                crate::types::constants::PARAM_DECAY,
            ));
        }
        None
    }

    #[must_use]
    pub(crate) fn drum_subpad_default_fallback(
        node_params: &HashMap<String, serde_json::Value>,
        param_name: &str,
    ) -> Option<f64> {
        const MS_PER_SEC: f64 = 1000.0;
        const DECAY_MS_THRESHOLD: f64 = 10.0;

        let trimmed = param_name.trim();
        let (pad_idx, kind) = Self::resolve_drum_fallback_pad_and_kind(node_params, trimmed)?;
        let pad_key = format!("pad{pad_idx}_{kind}");
        let is_raw_pad_key = trimmed.to_ascii_lowercase().starts_with("pad");

        if kind == crate::types::constants::PARAM_DECAY && !is_raw_pad_key {
            let to_si = |raw: f64| {
                if raw > DECAY_MS_THRESHOLD {
                    raw / MS_PER_SEC
                } else {
                    raw
                }
            };
            let canon =
                crate::evaluator::expressions::song_param_query::canonical_param_name(param_name);
            if let Some(v) = node_params
                .get(param_name)
                .or_else(|| node_params.get(canon.as_ref()))
                .and_then(serde_json::Value::as_f64)
            {
                return Some(to_si(v));
            }
            let explicit_type = node_params
                .get(crate::types::constants::PARAM_TYPE)
                .or_else(|| node_params.get("drum_type"))
                .and_then(serde_json::Value::as_str);
            if let Some(kit_dec) = node_params
                .get(crate::types::constants::PARAM_DECAY)
                .or_else(|| node_params.get(crate::types::constants::PARAM_DEC))
                .and_then(serde_json::Value::as_f64)
            {
                let applies_in_si = explicit_type.is_none_or(|t| {
                    crate::audio_engine_bridge::drum_params::drum_type_to_pad_index(t) == pad_idx
                });
                if applies_in_si {
                    return Some(to_si(kit_dec));
                }
            }
            let mut translated = HashMap::new();
            crate::audio_engine_bridge::drum_params::translate_drum_params_from_config(
                node_params,
                &mut translated,
            );
            let norm = translated
                .get(&pad_key)
                .copied()
                .map(f64::from)
                .or_else(|| {
                    node_params
                        .get(&pad_key)
                        .and_then(serde_json::Value::as_f64)
                })
                .or_else(|| {
                    crate::audio_engine_bridge::create_audio_module(
                        crate::types::constants::MODULE_DRUM_MACHINE,
                    )
                    .get_parameter(&pad_key)
                    .and_then(|v| v.as_control())
                    .map(f64::from)
                })?;
            let max_sec =
                f64::from(crate::audio_engine_bridge::drum_params::DRUM_MAX_DECAY_MS) / MS_PER_SEC;
            return Some(norm * max_sec);
        }

        if let Some(v) = node_params
            .get(&pad_key)
            .and_then(serde_json::Value::as_f64)
        {
            return Some(v);
        }
        crate::audio_engine_bridge::create_audio_module(
            crate::types::constants::MODULE_DRUM_MACHINE,
        )
        .get_parameter(&pad_key)
        .and_then(|v| v.as_control())
        .map(f64::from)
    }
}
