//! Zero-allocation per-curve dispatch cache for [`super::AudioRuntime::evaluate_automation_curves`].
//!
//! Pre-resolves node IDs, canonical parameter names (`Cow::Borrowed` for standard parameters),
//! SI-to-engine scaling rules, [`audio_engine::graph::ParamUnit`] conversions, companion
//! `{track}_filter` targets, and upstream `ModMapNode` IDs once per loaded graph epoch so
//! 32-frame fast-automation passes perform pure scalar arithmetic with zero `String` allocations
//! or `ModuleRegistry` lookups.

use alloc::{
    borrow::Cow,
    boxed::Box,
    format,
    string::{String, ToString},
    vec::Vec,
};

use audio_engine::graph::{NodeId, ParamUnit};

use super::{AudioRuntime, types::AutomationCurve};
use crate::{
    audio_engine_bridge::{
        ENV_MOD_SCALING, drum_params::drum_pad_cv_port_name, module_registry,
        resolve_automatable_parameter, resolve_canonical_module, translate_runtime_param_updates,
        wiring_and_params,
    },
    evaluator::constants::{KW_BPM, PARAM_DRIVE},
    types::constants::{
        MODULE_DRUM_MACHINE, MODULE_FM, MODULE_LADDER_FILTER, MODULE_POLY_SYNTH, MODULE_REVERB,
        MODULE_SYNTH, MODULE_WAVETABLE, PARAM_BRIGHTNESS, PARAM_CUTOFF, PARAM_DAMP, PARAM_DAMPING,
        PARAM_DECAY, PARAM_ENV_MOD, PARAM_FILTER_ENV_AMOUNT, PARAM_GAIN, PARAM_RES,
        PARAM_RESONANCE, PARAM_ROOM, PARAM_TONE, PARAM_VOL, PARAM_VOLUME, is_terminal_node,
    },
};

const LADDER_UNITY_DRIVE: f64 = 1.0;
const ZERO_DRIVE: f64 = 0.0;
const WAVEGUIDE_BRIGHTNESS_MAX_HZ: f64 = 12_000.0;
const LADDER_NORMALIZED_RES_MAX: f32 = 1.0;
const LADDER_RES_SELF_OSC_SCALE: f32 = 4.0;
const POLY_SYNTH_GLIDE_TAU_RATIO: f32 = 0.25 * 44_100.0 / 2_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreScaleRule {
    Identity,
    WaveguideDecay,
    WaveguideBrightness,
    LadderDriveNonNeg,
    PolySynthDrive,
    PolySynthSaturation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineScaleRule {
    Identity,
    LadderDriveCurve,
    SynthEnvMod,
    LadderNormRes,
    PolySynthGlide,
}

#[derive(Debug, Clone)]
pub struct CachedParamDispatchTarget {
    pub node_id: NodeId,
    pub param_cow: Cow<'static, str>,
    pub baseline_key: (NodeId, String),
    pub mod_map_ids: Box<[NodeId]>,
    pub pre_scale: PreScaleRule,
    pub engine_scale: EngineScaleRule,
    pub unit: Option<ParamUnit>,
}

impl CachedParamDispatchTarget {
    #[inline]
    #[must_use]
    pub fn scale_value(&self, value: f64) -> f32 {
        let pre = match self.pre_scale {
            PreScaleRule::Identity => value,
            PreScaleRule::WaveguideDecay => {
                wiring_and_params::scale_waveguide_decay_to_feedback(value)
            }
            PreScaleRule::WaveguideBrightness => {
                if value > LADDER_UNITY_DRIVE {
                    (value / WAVEGUIDE_BRIGHTNESS_MAX_HZ).clamp(ZERO_DRIVE, LADDER_UNITY_DRIVE)
                } else {
                    value
                }
            }
            PreScaleRule::LadderDriveNonNeg => value.max(ZERO_DRIVE),
            PreScaleRule::PolySynthDrive => {
                wiring_and_params::scale_polysynth_drive_to_timbre(value)
            }
            PreScaleRule::PolySynthSaturation => value.clamp(ZERO_DRIVE, LADDER_UNITY_DRIVE),
        };

        let effective = match self.engine_scale {
            EngineScaleRule::LadderDriveCurve => wiring_and_params::scale_ladder_filter_drive(pre),
            _ => pre,
        };
        let mut val = effective as f32;
        match self.engine_scale {
            EngineScaleRule::SynthEnvMod => {
                if val.abs() <= 1.0 {
                    val *= ENV_MOD_SCALING;
                }
            }
            EngineScaleRule::LadderNormRes => {
                if val > 0.0 && val <= LADDER_NORMALIZED_RES_MAX {
                    val *= LADDER_RES_SELF_OSC_SCALE;
                }
            }
            EngineScaleRule::PolySynthGlide => {
                if val > 0.0 {
                    val *= POLY_SYNTH_GLIDE_TAU_RATIO;
                }
            }
            EngineScaleRule::Identity | EngineScaleRule::LadderDriveCurve => {}
        }
        if let Some(unit) = self.unit {
            val = unit.from_si(val);
        }
        val
    }
}

#[derive(Debug, Clone)]
pub struct CachedAutomationDispatch {
    pub graph_epoch: u64,
    pub target_ptr: usize,
    pub target_len: usize,
    pub param_ptr: usize,
    pub param_len: usize,
    pub is_bpm_target: bool,
    pub use_dynamic_fallback: bool,
    pub static_targets: [Option<CachedParamDispatchTarget>; 2],
}

impl CachedAutomationDispatch {
    #[inline]
    #[must_use]
    pub fn matches(&self, graph_epoch: u64, auto: &AutomationCurve) -> bool {
        self.graph_epoch == graph_epoch
            && self.target_ptr == auto.target_id.as_ptr() as usize
            && self.target_len == auto.target_id.len()
            && self.param_ptr == auto.parameter.as_ptr() as usize
            && self.param_len == auto.parameter.len()
    }
}

/// Interns common `audio_engine` parameter names to `Cow::Borrowed` so `AudioCommand::UpdateParam`
/// clones a register-sized slice descriptor with zero heap allocation.
#[must_use]
fn intern_static_engine_param(name: &str) -> Cow<'static, str> {
    const STATIC_PARAM_NAMES: &[&str] = &[
        "cutoff",
        "resonance",
        "res",
        "drive",
        "gain",
        "pan",
        "mix",
        "decay",
        "attack",
        "sustain",
        "release",
        "width",
        "depth",
        "rate",
        "feedback",
        "damping",
        "pre_delay",
        "size",
        "er_level",
        "rt60",
        "low_rt60_mult",
        "high_damping_hz",
        "mod_rate",
        "mod_depth",
        "tension",
        "shimmer",
        "send_level",
        "mode",
        "tone",
        "timbre",
        "morph",
        "q",
        "q_factor",
        "vowel",
        "low_freq",
        "low_gain",
        "peak1_freq",
        "peak1_gain",
        "peak1_q",
        "peak2_freq",
        "peak2_gain",
        "peak2_q",
        "high_freq",
        "high_gain",
        "thresh",
        "threshold",
        "ratio",
        "makeup",
        "knee",
        "ceiling",
        "lookahead",
        "lookahead_ms",
        "oversample",
        "sidechain_hpf",
        "crossover",
        "crossover1",
        "crossover2",
        "mono_amount",
        "mono_crossover",
        "mono_width",
        "center",
        "amount",
        "scale",
        "pitch",
        "detune",
        "spread",
        "unison",
        "glide",
        "portamento",
        "filter_env_amount",
        "env_mod",
        "sub_level",
        "osc_mix",
        "vibrato_rate",
        "vibrato_depth",
        "vibrato_delay",
        "slop",
        "osc_sync",
        "fm_amount",
        "warmth",
        "wow_depth",
        "flutter_depth",
        "haas_ms",
        "freq_width",
        "time",
        "rolloff",
        "partials_count",
        "bypass",
    ];
    for &s in STATIC_PARAM_NAMES {
        if s == name {
            return Cow::Borrowed(s);
        }
    }
    Cow::Owned(name.to_string())
}

fn resolve_automatable_with_fallback(canonical_module: &str, param: &str) -> Option<String> {
    resolve_automatable_parameter(canonical_module, param).or_else(|| {
        let fallback_alias = match param.trim() {
            PARAM_RES => Some(PARAM_RESONANCE),
            "lpf" | "cut" => Some(PARAM_CUTOFF),
            "drv" => Some(PARAM_DRIVE),
            "position" if canonical_module == MODULE_WAVETABLE => Some("morph"),
            "harmonics" | "partials" if canonical_module == "Additive" => Some("partials_count"),
            PARAM_DECAY | "fb" if canonical_module == "Waveguide" => Some("feedback"),
            PARAM_BRIGHTNESS if canonical_module == "Waveguide" => Some(PARAM_TONE),
            PARAM_ROOM | "room_size"
                if canonical_module == MODULE_REVERB || canonical_module == "Spring" =>
            {
                Some(PARAM_DECAY)
            }
            PARAM_DAMP
                if canonical_module == MODULE_REVERB
                    || canonical_module == "Spring"
                    || canonical_module == "Delay"
                    || canonical_module == "PingPongDelay" =>
            {
                Some(PARAM_DAMPING)
            }
            PARAM_VOL | PARAM_VOLUME | "level" => Some(PARAM_GAIN),
            "cutoff" if canonical_module == "Vinyl" => Some("rolloff"),
            "filter_env" => Some(PARAM_FILTER_ENV_AMOUNT),
            _ => None,
        };
        fallback_alias.and_then(|alias| resolve_automatable_parameter(canonical_module, alias))
    })
}

fn build_single_target(
    runtime: &AudioRuntime,
    node_id: NodeId,
    canonical_module: &str,
    raw_param: &str,
) -> Option<CachedParamDispatchTarget> {
    let resolved_param = resolve_automatable_with_fallback(canonical_module, raw_param)?;
    let raw_trimmed = raw_param.trim();
    let pre_scale = if canonical_module == "Waveguide" && raw_trimmed == PARAM_DECAY {
        PreScaleRule::WaveguideDecay
    } else if canonical_module == "Waveguide" && raw_trimmed == PARAM_BRIGHTNESS {
        PreScaleRule::WaveguideBrightness
    } else if canonical_module == MODULE_LADDER_FILTER && resolved_param == PARAM_DRIVE {
        PreScaleRule::LadderDriveNonNeg
    } else if canonical_module == MODULE_POLY_SYNTH
        && (raw_trimmed.eq_ignore_ascii_case("drive") || raw_trimmed.eq_ignore_ascii_case("drv"))
    {
        PreScaleRule::PolySynthDrive
    } else if canonical_module == MODULE_POLY_SYNTH
        && raw_trimmed.eq_ignore_ascii_case("saturation")
    {
        PreScaleRule::PolySynthSaturation
    } else {
        PreScaleRule::Identity
    };

    let engine_scale = if canonical_module == MODULE_LADDER_FILTER && resolved_param == PARAM_DRIVE
    {
        EngineScaleRule::LadderDriveCurve
    } else if resolved_param == PARAM_ENV_MOD && canonical_module == MODULE_SYNTH {
        EngineScaleRule::SynthEnvMod
    } else if canonical_module == MODULE_LADDER_FILTER
        && matches!(
            resolved_param.as_str(),
            PARAM_RES | PARAM_RESONANCE | "filter_res" | "filter_resonance"
        )
    {
        EngineScaleRule::LadderNormRes
    } else if canonical_module == MODULE_POLY_SYNTH
        && matches!(resolved_param.as_str(), "glide" | "portamento")
    {
        EngineScaleRule::PolySynthGlide
    } else {
        EngineScaleRule::Identity
    };

    let unit = module_registry().get_parameter_unit_kind(canonical_module, &resolved_param);
    let lower_param = resolved_param.to_ascii_lowercase();
    let cv_alias = drum_pad_cv_port_name(&lower_param).filter(|alias| *alias != lower_param);
    let mut mm_vec = Vec::new();
    for key in [Some((node_id, lower_param)), cv_alias.map(|a| (node_id, a))]
        .into_iter()
        .flatten()
    {
        if let Some(ids) = runtime.mod_map_targets.get(&key) {
            mm_vec.extend_from_slice(ids);
        }
    }

    let param_cow = intern_static_engine_param(&resolved_param);
    Some(CachedParamDispatchTarget {
        node_id,
        param_cow,
        baseline_key: (node_id, resolved_param),
        mod_map_ids: mm_vec.into_boxed_slice(),
        pre_scale,
        engine_scale,
        unit,
    })
}

fn resolve_companion_filter_target(
    runtime: &AudioRuntime,
    target_name: &str,
    raw_param: &str,
) -> Option<CachedParamDispatchTarget> {
    let mapped_param = match raw_param.trim().to_ascii_lowercase().as_str() {
        "cutoff" | "cut" | "lpf" => PARAM_CUTOFF,
        "res" | "resonance" => PARAM_RESONANCE,
        "drive" | "drv" => PARAM_DRIVE,
        _ => return None,
    };
    if target_name.ends_with(crate::evaluator::AUTO_FILTER_SUFFIX) {
        return None;
    }
    let lookup_af = |stem: &str| -> Option<NodeId> {
        let cand = format!("{stem}{}", crate::evaluator::AUTO_FILTER_SUFFIX);
        runtime.name_to_node_id.get(&cand).copied().or_else(|| {
            runtime
                .name_to_node_id
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(&cand))
                .map(|(_, &id)| id)
        })
    };
    let auto_filter_id = lookup_af(target_name).or_else(|| {
        let g = runtime.current_graph.as_ref()?;
        if let Some(target_cfg) = g.nodes.get(target_name) {
            let target_canon = resolve_canonical_module(&target_cfg.module_type);
            if !translate_runtime_param_updates(
                &target_canon,
                &target_cfg.params,
                mapped_param,
                1.0,
            )
            .is_empty()
            {
                return None;
            }
        }
        let root = crate::evaluator::routing_graph::find_root_generator(
            target_name,
            &g.nodes,
            &g.connections,
        );
        (root != target_name).then(|| lookup_af(&root)).flatten()
    })?;
    build_single_target(runtime, auto_filter_id, MODULE_LADDER_FILTER, mapped_param)
}

impl AudioRuntime {
    pub(crate) fn build_cached_automation_dispatch(
        &self,
        auto: &AutomationCurve,
    ) -> CachedAutomationDispatch {
        let is_bpm_target = (is_terminal_node(&auto.target_id) || auto.target_id == "transport")
            && auto.parameter == KW_BPM;

        let tgt_module = self
            .current_graph
            .as_ref()
            .and_then(|g| g.nodes.get(&auto.target_id))
            .map_or("", |n| n.module_type.as_str());
        let canonical = resolve_canonical_module(tgt_module);

        let is_dynamic = canonical == MODULE_DRUM_MACHINE
            || (canonical == MODULE_FM
                && matches!(
                    auto.parameter.trim().to_ascii_lowercase().as_str(),
                    "algo" | "algorithm" | "index" | "mod_index" | "fm_depth" | "depth"
                ));

        let static_targets = if is_dynamic {
            [None, None]
        } else {
            let primary = self
                .name_to_node_id
                .get(&auto.target_id)
                .copied()
                .and_then(|nid| build_single_target(self, nid, &canonical, &auto.parameter));
            let companion = resolve_companion_filter_target(self, &auto.target_id, &auto.parameter);
            [primary, companion]
        };

        CachedAutomationDispatch {
            graph_epoch: self.graph_epoch,
            target_ptr: auto.target_id.as_ptr() as usize,
            target_len: auto.target_id.len(),
            param_ptr: auto.parameter.as_ptr() as usize,
            param_len: auto.parameter.len(),
            is_bpm_target,
            use_dynamic_fallback: is_dynamic,
            static_targets,
        }
    }
}
