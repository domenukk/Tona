//! Module port metadata caching and input/output/modulation/automation port resolution.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use audio_engine::graph::PortDefinition;
#[cfg(feature = "std")]
use hashbrown::HashMap;

use super::{
    MODULE_DRUM_MACHINE, MODULE_POLY_SYNTH, PARAM_CENTS, PARAM_CUTOFF, PARAM_DETUNE, PARAM_FINE,
    PARAM_FREQ, PARAM_FREQUENCY, PARAM_OSC1_WAVEFORM, PARAM_PITCH, PARAM_TUNE, PARAM_WAVEFORM,
    PORT_IN, PORT_OUT, PORT_PARAM_MOD_IN, create_audio_module, drum_params, drum_type_to_pad_index,
    is_plugin_param_key, module_registry, resolve_parameter_name,
};

#[derive(Clone)]
struct CachedModulePortMetadata {
    definition: audio_engine::graph::NodeDefinition,
    parameter_names: Vec<String>,
}

#[must_use]
fn build_module_port_metadata(canonical_module: &str) -> CachedModulePortMetadata {
    let dummy_node = create_audio_module(canonical_module);
    let definition = dummy_node.definition();
    let mut parameter_names: Vec<String> = dummy_node
        .parameters()
        .into_iter()
        .map(|p| p.name)
        .collect();
    for input in &definition.inputs {
        if dummy_node.get_parameter(&input.name).is_some()
            && !parameter_names
                .iter()
                .any(|p| p.eq_ignore_ascii_case(&input.name))
        {
            parameter_names.push(input.name.clone());
        }
    }
    CachedModulePortMetadata {
        definition,
        parameter_names,
    }
}

fn with_cached_module_port_metadata<R>(
    canonical_module: &str,
    f: impl FnOnce(&CachedModulePortMetadata) -> R,
) -> R {
    #[cfg(feature = "std")]
    {
        use std::sync::{Mutex, OnceLock};
        static PORT_META_CACHE: OnceLock<Mutex<HashMap<String, CachedModulePortMetadata>>> =
            OnceLock::new();
        let cache = PORT_META_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        {
            let guard = match cache.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            if let Some(meta) = guard.get(canonical_module) {
                return f(meta);
            }
        }
        let built = build_module_port_metadata(canonical_module);
        let out = f(&built);
        let mut guard = match cache.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.insert(canonical_module.to_string(), built);
        out
    }
    #[cfg(not(feature = "std"))]
    {
        static PORT_META_CACHE: spin::Once<
            spin::Mutex<hashbrown::HashMap<String, CachedModulePortMetadata>>,
        > = spin::Once::new();
        let cache = PORT_META_CACHE.call_once(|| spin::Mutex::new(hashbrown::HashMap::new()));
        {
            let guard = cache.lock();
            if let Some(meta) = guard.get(canonical_module) {
                return f(meta);
            }
        }
        let built = build_module_port_metadata(canonical_module);
        let out = f(&built);
        cache.lock().insert(canonical_module.to_string(), built);
        out
    }
}

pub(super) fn has_cached_module_parameter_name(
    canonical_module: &str,
    lookup: &str,
    resolved: &str,
) -> bool {
    with_cached_module_port_metadata(canonical_module, |meta| {
        meta.parameter_names
            .iter()
            .any(|p| p.eq_ignore_ascii_case(lookup) || p.eq_ignore_ascii_case(resolved))
    })
}

/// Returns the cached [`audio_engine::graph::NodeDefinition`] for `canonical_module`
/// without allocating a new DSP module instance on repeated calls.
#[must_use]
pub fn cached_module_definition(canonical_module: &str) -> audio_engine::graph::NodeDefinition {
    with_cached_module_port_metadata(canonical_module, |meta| meta.definition.clone())
}

/// Resolves the default or parameter-targeted input port for a given canonical module type.
#[must_use]
pub fn resolve_target_port(canonical_module: &str, target_param: Option<&str>) -> String {
    with_cached_module_port_metadata(canonical_module, |meta| {
        let def = &meta.definition;
        if let Some(param) = target_param
            .map(str::trim)
            .filter(|param| !param.is_empty())
        {
            if let Some(port) = resolve_named_input_port(canonical_module, &def.inputs, param) {
                return port;
            }
            audio_engine::logging::warn!(
                "resolve_target_port: unknown target port '{param}' on module \
                 '{canonical_module}'; falling back to its default audio input"
            );
        }
        if let Some(port) = def.inputs.first() {
            return port.name.clone();
        }
        PORT_IN.to_string()
    })
}

/// Resolves `target_param` to a concrete modulatable input port on `canonical_module`, returning
/// `None` instead of falling back onto default `"midi"` or audio `"in"` ports (`R16-F02`).
#[must_use]
pub fn resolve_modulation_target_port(
    canonical_module: &str,
    target_param: &str,
) -> Option<String> {
    let trimmed = target_param.trim();
    if trimmed.is_empty() {
        return None;
    }
    with_cached_module_port_metadata(canonical_module, |meta| {
        if let Some(port) =
            resolve_named_input_port(canonical_module, &meta.definition.inputs, trimmed)
        {
            return Some(port);
        }
        if (canonical_module == crate::types::constants::MODULE_VST3
            || canonical_module == crate::types::constants::MODULE_CLAP)
            && (is_plugin_param_key(trimmed)
                || audio_engine::modules::plugin_host_common::resolve_default_plugin_param_name(
                    trimmed,
                )
                .is_some())
        {
            return Some(PORT_PARAM_MOD_IN.to_string());
        }
        None
    })
}

/// Resolves `param` to a concrete automatable parameter or control input port on `canonical_module`,
/// or returns `None` when the module has no matching parameter or input port.
///
/// Unlike [`resolve_target_port`], this never falls back to the module's default audio input port
/// (`in` / `in_signal`), and also matches `#[parameter]` fields exposed via
/// [`audio_engine::graph::GraphNode::parameters`] or [`audio_engine::graph::GraphNode::get_parameter`].
#[must_use]
pub fn resolve_automatable_parameter(canonical_module: &str, param: &str) -> Option<String> {
    let trimmed = param.trim();
    if trimmed.is_empty() {
        return None;
    }
    if canonical_module.eq_ignore_ascii_case(MODULE_POLY_SYNTH)
        && trimmed.eq_ignore_ascii_case(crate::types::constants::PARAM_MIX)
    {
        return None;
    }
    if (canonical_module == crate::types::constants::MODULE_VST3
        || canonical_module == crate::types::constants::MODULE_CLAP)
        && (is_plugin_param_key(trimmed)
            || audio_engine::modules::plugin_host_common::resolve_default_plugin_param_name(
                trimmed,
            )
            .is_some())
    {
        return Some(trimmed.to_ascii_lowercase());
    }
    let resolved = resolve_parameter_name(canonical_module, trimmed);
    with_cached_module_port_metadata(canonical_module, |meta| {
        for candidate in [resolved.as_str(), trimmed] {
            if let Some(found) = meta
                .parameter_names
                .iter()
                .find(|p| p.eq_ignore_ascii_case(candidate))
            {
                return Some(found.clone());
            }
        }
        resolve_named_input_port(canonical_module, &meta.definition.inputs, trimmed)
    })
}

/// Input port among `inputs` that `param` names, or `None` when the module has no such port.
///
/// Matches the port name directly or through a module / engine alias (tuning, waveform and
/// plugin-parameter forms included). Unlike [`resolve_target_port`] it never falls back to the
/// default input.
#[must_use]
pub fn resolve_named_input_port(
    canonical_module: &str,
    inputs: &[PortDefinition],
    param: &str,
) -> Option<String> {
    let find_input = |name: &str| {
        inputs
            .iter()
            .find(|port| port.name.eq_ignore_ascii_case(name))
            .map(|port| port.name.clone())
    };

    if let Some(port) = find_input(param) {
        return Some(port);
    }
    if canonical_module == MODULE_DRUM_MACHINE
        && let Some(port) = drum_params::drum_pad_cv_port_name(param).and_then(|p| find_input(&p))
    {
        return Some(port);
    }

    let resolved_mod_param = module_registry().resolve_parameter_name(canonical_module, param);
    if let Some(port) = find_input(&resolved_mod_param) {
        return Some(port);
    }

    for &(alias, canonical_target) in audio_engine::modules::names::PARAM_ALIASES {
        if param.eq_ignore_ascii_case(alias) {
            if let Some(port) = find_input(canonical_target) {
                return Some(port);
            }
            if canonical_target.eq_ignore_ascii_case(PARAM_WAVEFORM)
                && let Some(port) = find_input(PARAM_OSC1_WAVEFORM)
            {
                return Some(port);
            }
        }
    }

    if [
        PARAM_DETUNE,
        PARAM_TUNE,
        PARAM_PITCH,
        PARAM_FINE,
        PARAM_CENTS,
        PARAM_FREQ,
        PARAM_FREQUENCY,
    ]
    .contains(&param.to_ascii_lowercase().as_str())
        && let Some(port) = inputs.iter().find(|p| {
            p.name.eq_ignore_ascii_case(PARAM_PITCH)
                || p.name.eq_ignore_ascii_case(PARAM_DETUNE)
                || p.name.eq_ignore_ascii_case(PARAM_TUNE)
                || p.name.eq_ignore_ascii_case(PARAM_CUTOFF)
        })
    {
        return Some(port.name.clone());
    }

    if param.eq_ignore_ascii_case(PARAM_WAVEFORM)
        && let Some(port) = find_input(PARAM_OSC1_WAVEFORM)
    {
        return Some(port);
    }

    if (canonical_module == crate::types::constants::MODULE_VST3
        || canonical_module == crate::types::constants::MODULE_CLAP)
        && inputs.iter().any(|p| p.name == PORT_PARAM_MOD_IN)
        && (is_plugin_param_key(param)
            || audio_engine::modules::plugin_host_common::resolve_default_plugin_param_name(param)
                .is_some())
    {
        return Some(PORT_PARAM_MOD_IN.to_string());
    }

    None
}

/// Resolves the default or parameter-targeted output port for a given canonical module type.
#[must_use]
pub fn resolve_source_port(canonical_module: &str, source_param: Option<&str>) -> String {
    with_cached_module_port_metadata(canonical_module, |meta| {
        let def = &meta.definition;
        if let Some(param) = source_param {
            let p_trimmed = param.trim();
            if !p_trimmed.is_empty() {
                if let Some(port) = def
                    .outputs
                    .iter()
                    .find(|p| p.name.eq_ignore_ascii_case(p_trimmed))
                {
                    return port.name.clone();
                }
                if let Some(rest) = p_trimmed
                    .strip_prefix("aux_out_")
                    .or_else(|| p_trimmed.strip_prefix("aux_"))
                    .or_else(|| p_trimmed.strip_prefix("aux"))
                {
                    let candidate = alloc::format!("aux_out_{rest}");
                    if let Some(port) = def
                        .outputs
                        .iter()
                        .find(|p| p.name.eq_ignore_ascii_case(&candidate))
                    {
                        return port.name.clone();
                    }
                }
                if let Some(rest) = p_trimmed
                    .strip_prefix("out_")
                    .or_else(|| p_trimmed.strip_prefix("out"))
                {
                    let candidate = alloc::format!("audio_out_{rest}");
                    if let Some(port) = def
                        .outputs
                        .iter()
                        .find(|p| p.name.eq_ignore_ascii_case(&candidate))
                    {
                        return port.name.clone();
                    }
                }
                if canonical_module == MODULE_DRUM_MACHINE {
                    let voice_name = p_trimmed.strip_prefix("out_").unwrap_or(p_trimmed);
                    let pad_idx = drum_type_to_pad_index(voice_name);
                    let pad_port = alloc::format!("pad{pad_idx}");
                    if let Some(port) = def
                        .outputs
                        .iter()
                        .find(|p| p.name.eq_ignore_ascii_case(&pad_port))
                    {
                        return port.name.clone();
                    }
                }
                return p_trimmed.to_string();
            }
        }
        if let Some(port) = def.outputs.first() {
            return port.name.clone();
        }
        PORT_OUT.to_string()
    })
}
