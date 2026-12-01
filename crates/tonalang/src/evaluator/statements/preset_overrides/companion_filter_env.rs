//! Companion `{track}_fenv` envelope and `ModMap` wiring for generators without native filter envelopes.

use crate::evaluator::{Evaluator, HashMap, String, ToString};

const ZERO_DRIVE: f64 = 0.0;
const ZERO_CUTOFF_HZ: f64 = 0.0;
const DEFAULT_FENV_AMOUNT: f64 = 0.5;
const DEFAULT_FENV_ATTACK_S: f64 = 0.005;
const DEFAULT_FENV_DECAY_S: f64 = 0.2;
const DEFAULT_FENV_SUSTAIN: f64 = 0.0;
const DEFAULT_FENV_RELEASE_S: f64 = 0.1;
const FENV_ZERO_EPS: f64 = 1.0e-6;
const HZ_AMOUNT_THRESHOLD: f64 = 10.0;
const FENV_HZ_PER_UNIT: f64 = 4_000.0;
const MOD_MAP_LINEAR_CURVE: f64 = 0.0;
const MOD_MAP_UNITY_AMOUNT: f64 = 1.0;
const AUTO_FILTER_ENV_MAP_SUFFIX: &str = "_fenv_map";

impl Evaluator {
    #[must_use]
    pub(crate) fn uses_companion_filter_env(gen_canonical: &str) -> bool {
        !gen_canonical.is_empty()
            && !matches!(
                gen_canonical,
                crate::types::constants::MODULE_POLY_SYNTH
                    | crate::types::constants::MODULE_SYNTH
                    | crate::types::constants::MODULE_SAMPLER
                    | crate::types::constants::MODULE_FM
                    | crate::types::constants::MODULE_DRUM_MACHINE
            )
            && !crate::evaluator::routing_graph::module_exposes_port(
                gen_canonical,
                crate::types::constants::PARAM_FILTER_ENV_AMOUNT,
            )
    }

    #[must_use]
    pub(crate) fn is_companion_filter_env_key(k: &str) -> bool {
        matches!(
            k.trim().to_ascii_lowercase().as_str(),
            "filter_env_amount"
                | "filter_env"
                | "env_mod"
                | "filter_adsr"
                | "filter_attack"
                | "filter_decay"
                | "filter_sustain"
                | "filter_release"
        )
    }

    #[must_use]
    pub(crate) fn scale_companion_fenv_mod_amount(raw_amt: f64) -> f64 {
        const MIN_NONZERO_HZ_MOD: f64 = 10.05;
        if raw_amt.abs() <= FENV_ZERO_EPS {
            ZERO_DRIVE
        } else if raw_amt.abs() <= HZ_AMOUNT_THRESHOLD {
            let hz = raw_amt * FENV_HZ_PER_UNIT;
            if hz.abs() < MIN_NONZERO_HZ_MOD {
                MIN_NONZERO_HZ_MOD.copysign(hz)
            } else {
                hz
            }
        } else {
            raw_amt
        }
    }

    pub(crate) fn upsert_companion_fenv_node(&mut self, root_id: &str) -> String {
        let fenv_id = alloc::format!("{root_id}{}", super::AUTO_FILTER_ENV_SUFFIX);
        let (attack, decay, sustain, release) = if let Some(rn) = self.nodes.get(root_id) {
            (
                rn.params
                    .get("filter_attack")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(DEFAULT_FENV_ATTACK_S),
                rn.params
                    .get(crate::types::constants::PARAM_FILTER_DECAY)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(DEFAULT_FENV_DECAY_S),
                rn.params
                    .get("filter_sustain")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(DEFAULT_FENV_SUSTAIN),
                rn.params
                    .get("filter_release")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(DEFAULT_FENV_RELEASE_S),
            )
        } else {
            (
                DEFAULT_FENV_ATTACK_S,
                DEFAULT_FENV_DECAY_S,
                DEFAULT_FENV_SUSTAIN,
                DEFAULT_FENV_RELEASE_S,
            )
        };
        self.nodes.insert(
            fenv_id.clone(),
            crate::types::AudioNodeConfig {
                id: fenv_id.clone(),
                module_type: audio_engine::modules::names::MODULE_ENVELOPE.to_string(),
                params: HashMap::from([
                    ("attack".to_string(), serde_json::Value::from(attack)),
                    ("decay".to_string(), serde_json::Value::from(decay)),
                    ("sustain".to_string(), serde_json::Value::from(sustain)),
                    ("release".to_string(), serde_json::Value::from(release)),
                ]),
            },
        );
        self.explicitly_routed_sources.insert(fenv_id.clone());
        fenv_id
    }

    pub(crate) fn sync_companion_filter_env(&mut self, root_id: &str, filter_id: &str) {
        let Some(root_node) = self.nodes.get(root_id) else {
            return;
        };
        let gen_canon =
            crate::audio_engine_bridge::resolve_canonical_module(&root_node.module_type);
        if !Self::uses_companion_filter_env(&gen_canon) || !self.nodes.contains_key(filter_id) {
            return;
        }
        let amt_opt = root_node
            .params
            .get(crate::types::constants::PARAM_FILTER_ENV_AMOUNT)
            .or_else(|| root_node.params.get("env_mod"))
            .or_else(|| root_node.params.get("filter_env"))
            .and_then(serde_json::Value::as_f64);
        let has_fenv_adsr = root_node.params.keys().any(|k| {
            matches!(
                k.as_str(),
                "filter_attack"
                    | crate::types::constants::PARAM_FILTER_DECAY
                    | "filter_sustain"
                    | "filter_release"
            )
        });
        let raw_amt = amt_opt.unwrap_or(if has_fenv_adsr {
            DEFAULT_FENV_AMOUNT
        } else {
            ZERO_DRIVE
        });
        let fenv_id = alloc::format!("{root_id}{}", super::AUTO_FILTER_ENV_SUFFIX);
        let fenv_map_id = alloc::format!("{root_id}{AUTO_FILTER_ENV_MAP_SUFFIX}");
        self.connections.retain(|c| {
            !(c.is_modulation
                && (c.source_id == fenv_id || c.source_id == fenv_map_id)
                && c.target_id == filter_id)
        });
        if raw_amt.abs() <= FENV_ZERO_EPS {
            self.nodes.remove(&fenv_id);
            self.nodes.remove(&fenv_map_id);
            return;
        }
        if let Some(filter_node) = self.nodes.get_mut(filter_id)
            && filter_node
                .params
                .get(crate::types::constants::PARAM_CUTOFF)
                .and_then(serde_json::Value::as_f64)
                == Some(ZERO_CUTOFF_HZ)
        {
            filter_node.params.insert(
                crate::types::constants::PARAM_CUTOFF.to_string(),
                serde_json::Value::from(Self::DEFAULT_AUTO_FILTER_CUTOFF_HZ),
            );
        }
        let fenv_id = self.upsert_companion_fenv_node(root_id);
        let eff_amt = Self::scale_companion_fenv_mod_amount(raw_amt);
        self.connections.push(crate::types::AudioConnection {
            source_id: fenv_id,
            source_port: None,
            target_id: filter_id.to_string(),
            is_modulation: true,
            target_param: Some(crate::types::constants::PARAM_CUTOFF.to_string()),
            mod_amount: Some(eff_amt),
            mod_offset: None,
            mod_via: None,
        });
    }

    pub(crate) fn ensure_companion_filter_env_mapper(&mut self, root_id: &str) -> String {
        const MIN_LADDER_HZ: f64 = 10.0;
        const MAX_LADDER_HZ: f64 = 22_050.0;
        let filter_id = alloc::format!("{root_id}{}", crate::evaluator::AUTO_FILTER_SUFFIX);
        if !self.nodes.contains_key(&filter_id) && !self.has_existing_or_immediate_filter(root_id) {
            let _af = self.attach_companion_auto_filter(
                root_id,
                serde_json::Value::from(Self::DEFAULT_AUTO_FILTER_CUTOFF_HZ),
                serde_json::Value::from(Self::DEFAULT_AUTO_FILTER_RES),
                serde_json::Value::from(ZERO_DRIVE),
            );
        }
        let fenv_id = alloc::format!("{root_id}{}", super::AUTO_FILTER_ENV_SUFFIX);
        if !self.nodes.contains_key(&fenv_id) {
            let _created = self.upsert_companion_fenv_node(root_id);
        }
        let map_id = alloc::format!("{root_id}{AUTO_FILTER_ENV_MAP_SUFFIX}");
        if !self.nodes.contains_key(&map_id) {
            let base_cutoff = self
                .nodes
                .get(&filter_id)
                .and_then(|fn_cfg| fn_cfg.params.get(crate::types::constants::PARAM_CUTOFF))
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(Self::DEFAULT_AUTO_FILTER_CUTOFF_HZ)
                .clamp(MIN_LADDER_HZ, MAX_LADDER_HZ);
            let init_scale = self
                .connections
                .iter()
                .find(|c| c.is_modulation && c.source_id == fenv_id && c.target_id == filter_id)
                .and_then(|c| c.mod_amount)
                .unwrap_or(ZERO_DRIVE);
            self.connections.retain(|c| {
                !(c.is_modulation && c.source_id == fenv_id && c.target_id == filter_id)
            });
            self.nodes.insert(
                map_id.clone(),
                crate::types::AudioNodeConfig {
                    id: map_id.clone(),
                    module_type: audio_engine::modules::names::MODULE_MOD_MAP.to_string(),
                    params: HashMap::from([
                        ("center".to_string(), serde_json::Value::from(base_cutoff)),
                        ("scale".to_string(), serde_json::Value::from(init_scale)),
                        ("lower".to_string(), serde_json::Value::from(MIN_LADDER_HZ)),
                        ("upper".to_string(), serde_json::Value::from(MAX_LADDER_HZ)),
                        (
                            "curve".to_string(),
                            serde_json::Value::from(MOD_MAP_LINEAR_CURVE),
                        ),
                    ]),
                },
            );
            self.explicitly_routed_sources.insert(map_id.clone());
            self.connections.push(crate::types::AudioConnection {
                source_id: fenv_id,
                source_port: None,
                target_id: map_id.clone(),
                is_modulation: false,
                target_param: None,
                mod_amount: None,
                mod_offset: None,
                mod_via: None,
            });
            self.connections.push(crate::types::AudioConnection {
                source_id: map_id.clone(),
                source_port: None,
                target_id: filter_id,
                is_modulation: true,
                target_param: Some(crate::types::constants::PARAM_CUTOFF.to_string()),
                mod_amount: Some(MOD_MAP_UNITY_AMOUNT),
                mod_offset: None,
                mod_via: None,
            });
        }
        map_id
    }
}
