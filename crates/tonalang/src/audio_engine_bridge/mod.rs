//! First-Class Dynamic Audio Engine Bridge: Converts `Tona` AST & `CompiledGraph`
//! into `audio_engine`'s native `SerializedGraph`, modular Patch, and DSP Nodes.
//!
//! Uses a single-source-of-truth canonical registry with open-ended dynamic pass-through:
//! any renamed, newly added, or custom `audio_engine` module is supported automatically.

use alloc::{
    string::{String, ToString},
    vec::Vec,
};

use audio_engine::{
    data_model::LfoShape,
    graph::{NodeId, generate_node_id},
    modules::poly_synth::patch::PolySynthPatch,
    persistence::{SerializedGraph, SerializedNode, SerializedWire},
};
use hashbrown::HashMap;

use crate::types::{
    CompiledGraph,
    constants::{
        MODE_OVERDRIVE, MODULE_AMPLIFIER, MODULE_DRUM_MACHINE, MODULE_LFO, MODULE_MASTER_BUS,
        MODULE_MIXER, MODULE_OSCILLATOR, MODULE_POLY_SYNTH, MODULE_REVERB, MODULE_SYNTH,
        NODE_MASTER, PARAM_ACCENT, PARAM_ATTACK, PARAM_BRIGHTNESS, PARAM_BYPASS, PARAM_CENTS,
        PARAM_CHOKE, PARAM_CUT, PARAM_CUTOFF, PARAM_DAMP, PARAM_DAMPING, PARAM_DEC, PARAM_DECAY,
        PARAM_DETUNE, PARAM_ENV_MOD, PARAM_FILTER_TYPE, PARAM_FINE, PARAM_FREQ, PARAM_FREQUENCY,
        PARAM_GAIN, PARAM_LPF, PARAM_MASTER_TUNE, PARAM_MODE, PARAM_MONO_AMOUNT,
        PARAM_MONO_CROSSOVER, PARAM_MONO_OFF, PARAM_MONO_WIDTH, PARAM_MUTE, PARAM_MUTED, PARAM_OSC,
        PARAM_OSC1, PARAM_OSC1_WAVEFORM, PARAM_OSC2, PARAM_OSC2_WAVEFORM, PARAM_OSC3,
        PARAM_OSC3_WAVEFORM, PARAM_PITCH, PARAM_PRESET, PARAM_RELEASE, PARAM_RES, PARAM_RESONANCE,
        PARAM_ROOM, PARAM_SC_HPF, PARAM_SHAPE, PARAM_SIDECHAIN_HPF, PARAM_SLICE_LEN,
        PARAM_SLICE_START, PARAM_SOLO, PARAM_SOLOED, PARAM_STYLE, PARAM_SUSTAIN, PARAM_TONE,
        PARAM_TUNE, PARAM_TYPE, PARAM_VOL, PARAM_VOLUME, PARAM_WAVE, PARAM_WAVEFORM, PORT_IN,
        PORT_INPUT, PORT_OUT, PORT_PARAM_MOD_IN,
    },
};

/// Envelope modulation depth scaling factor for `MODULE_SYNTH`.
/// Converts a normalized 0.0–1.0 `env_mod` value to Hz range for filter modulation.
pub(crate) const ENV_MOD_SCALING: f32 = 4000.0;
/// Default cutoff frequency (Hz) for PolySynth/Synth when no cutoff parameter is specified.
pub(crate) const DEFAULT_CUTOFF_HZ: f32 = 10000.0;
/// Default bus headroom gain (`-10.46 dB`) for `DrumMachine` when `automix` is disabled and no
/// explicit `gain`/`vol` was set, keeping multi-pad simultaneous hits linear below `-1.5 dBTP`.
pub(crate) const DEFAULT_RAW_DRUM_HEADROOM_GAIN: f32 = 0.30;

#[cfg(feature = "std")]
struct RegistrySnapshot {
    registry: audio_engine::modules::ModuleRegistry,
    valid_parameters: Vec<String>,
    valid_parameters_set: hashbrown::HashSet<String>,
}

#[cfg(feature = "std")]
fn build_registry_snapshot(
    registry: audio_engine::modules::ModuleRegistry,
) -> &'static RegistrySnapshot {
    let valid_parameters = build_universal_valid_parameters_for(&registry);
    let valid_parameters_set = valid_parameters
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();
    alloc::boxed::Box::leak(alloc::boxed::Box::new(RegistrySnapshot {
        registry,
        valid_parameters,
        valid_parameters_set,
    }))
}

#[cfg(feature = "std")]
fn registry_snapshot_lock() -> &'static std::sync::RwLock<&'static RegistrySnapshot> {
    use std::sync::{OnceLock, RwLock};
    static SNAPSHOT: OnceLock<RwLock<&'static RegistrySnapshot>> = OnceLock::new();
    SNAPSHOT.get_or_init(|| {
        let registry = audio_engine::modules::ModuleRegistry::default();
        RwLock::new(build_registry_snapshot(registry))
    })
}

/// Registers (or replaces) a custom [`audio_engine::modules::ModuleDescriptor`] in `tonalang`.
///
/// Updates the shared registry so `.tona` constructors (`MyModule(...)`), inline FX chains
/// (`track.my_module(...)`), parameter validation, and `AudioRuntime` pick it up immediately.
#[cfg(feature = "std")]
pub fn register_custom_module(descriptor: audio_engine::modules::ModuleDescriptor) {
    let mut guard = registry_snapshot_lock()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut next_registry =
        audio_engine::modules::ModuleRegistry::from_descriptors(guard.registry.clone_descriptors());
    next_registry.register(descriptor);
    *guard = build_registry_snapshot(next_registry);
}

/// Unregisters a custom module by canonical name (or normalized `snake_case` spelling) from the
/// global `tonalang` module registry. Returns `true` if a module was removed.
#[cfg(feature = "std")]
pub fn unregister_custom_module(name: &str) -> bool {
    let mut guard = registry_snapshot_lock()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut next_registry =
        audio_engine::modules::ModuleRegistry::from_descriptors(guard.registry.clone_descriptors());
    if !next_registry.unregister(name) {
        return false;
    }
    *guard = build_registry_snapshot(next_registry);
    true
}

/// Returns a cached reference to the shared `ModuleRegistry`.
///
/// When the `std` feature is enabled (the default), the registry is lazily
/// initialized once and updated atomically whenever [`register_custom_module`] is called.
#[cfg(feature = "std")]
#[must_use]
pub fn module_registry() -> &'static audio_engine::modules::ModuleRegistry {
    &registry_snapshot_lock()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .registry
}

/// Returns a cached reference to the shared `ModuleRegistry` in `no_std` builds via `spin::Once`.
#[cfg(not(feature = "std"))]
#[must_use]
pub fn module_registry() -> &'static audio_engine::modules::ModuleRegistry {
    static REGISTRY: spin::Once<audio_engine::modules::ModuleRegistry> = spin::Once::new();
    REGISTRY.call_once(audio_engine::modules::ModuleRegistry::default)
}

/// Helper to construct the universal list of valid parameter names across all registered modules
/// and script-level keywords/shorthands (`no_std` fallback).
#[cfg(not(feature = "std"))]
pub(crate) fn build_universal_valid_parameters() -> Vec<String> {
    build_universal_valid_parameters_for(module_registry())
}

fn build_universal_valid_parameters_for(
    registry: &audio_engine::modules::ModuleRegistry,
) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();

    // Collect inputs from ALL registered modules to form the universal parameter vocabulary.
    // This is needed because tonalang uses a unified parameter namespace where any
    // parameter from any module can appear on any module declaration (the bridge maps
    // them to the correct audio engine input). As modules add new #[inputs], they
    // automatically become valid here — no manual list maintenance required.
    for desc in registry.get_registered_modules() {
        let module_node = (desc.factory)();
        let module_def = module_node.definition();
        for input in &module_def.inputs {
            names.push(input.name.clone());
        }
        for param in module_node.parameters() {
            names.push(param.name);
        }
        // Also include aliases from modules
        for &(alias, canonical_target) in desc.parameter_aliases {
            names.push(alias.to_string());
            names.push(canonical_target.to_string());
        }
    }

    // Script-level parameters handled by the evaluator/bridge (not declared in
    // any audio engine #[inputs], but valid in tonalang module declarations).
    // These include: aliases, envelope shorthands, routing params, and evaluator keywords.
    names.extend([
        // Voice & routing
        "voices".to_string(),
        "bus_members".to_string(),
        "from".to_string(),
        "to".to_string(),
        // Timing & sequencing
        "step".to_string(),
        "dur".to_string(),
        "duration".to_string(),
        "len".to_string(),
        "length".to_string(),
        "hits".to_string(),
        "count".to_string(),
        "every".to_string(),
        "accel".to_string(),
        "start".to_string(),
        "end".to_string(),
        "repeat".to_string(),
        "rep".to_string(),
        "curve".to_string(),
        // Module control
        PARAM_BYPASS.to_string(),
        PARAM_MUTE.to_string(),
        PARAM_MUTED.to_string(),
        PARAM_SOLO.to_string(),
        PARAM_SOLOED.to_string(),
        PARAM_PRESET.to_string(),
        PARAM_STYLE.to_string(),
        PARAM_MONO_CROSSOVER.to_string(),
        PARAM_MONO_AMOUNT.to_string(),
        PARAM_MONO_WIDTH.to_string(),
        PARAM_MONO_OFF.to_string(),
        PARAM_SC_HPF.to_string(),
        PARAM_SIDECHAIN_HPF.to_string(),
        "comp_sc_hpf".to_string(),
        "soundfont".to_string(),
        "sfz".to_string(),
        "zones".to_string(),
        // Parameter shorthands (mapped by the bridge, not declared in #[inputs])
        "att".to_string(),
        PARAM_DEC.to_string(),
        "rel".to_string(),
        "sus".to_string(),
        PARAM_CUT.to_string(),
        PARAM_FINE.to_string(),
        PARAM_ACCENT.to_string(),
        "bias".to_string(),
        PARAM_CHOKE.to_string(),
        "glide".to_string(),
        "chorus".to_string(),
        "bend".to_string(),
        "pitch_bend".to_string(),
        PARAM_MASTER_TUNE.to_string(),
        // Oscillator shorthands
        PARAM_OSC3.to_string(),
        "osc_mix".to_string(),
        "osc_detune".to_string(),
        "sub_osc".to_string(),
        "waveform_secondary".to_string(),
        // WarmTape / analog shorthands
        "flutter".to_string(),
        "flutter_rate".to_string(),
        "flutter_depth".to_string(),
        "wow".to_string(),
        "wow_rate".to_string(),
        "wow_depth".to_string(),
        // Sampler & DrumRack shorthands
        PARAM_SLICE_START.to_string(),
        PARAM_SLICE_LEN.to_string(),
        "slice_count".to_string(),
        "slices".to_string(),
        "start_ratio".to_string(),
        "end_ratio".to_string(),
        "transpose".to_string(),
        "pitch_shift".to_string(),
        "choke_group".to_string(),
        // Per-voice envelope params (handled by bridge, mapped to PolySynth state)
        "filter_attack".to_string(),
        "filter_decay".to_string(),
        "filter_sustain".to_string(),
        "filter_release".to_string(),
        "filter_env_amount".to_string(),
        "pitch_attack".to_string(),
        "pitch_decay".to_string(),
        "pitch_sustain".to_string(),
        "pitch_release".to_string(),
        "pitch_env_amount".to_string(),
        // Auto-filter meta-params & step articulation shorthands
        PARAM_LPF.to_string(),
        "mod".to_string(),
        "lfo".to_string(),
        "vels".to_string(),
        "velocities".to_string(),
        "gates".to_string(),
        "accents".to_string(),
        "cutoffs".to_string(),
        "filter".to_string(),
        // External plugin hosting & external signal sink string parameters
        "plugin_path".to_string(),
        tona_studio_protocol::tonarack_patch::PARAM_PATCH.to_string(),
        "ir".to_string(),
        "ir_path".to_string(),
        audio_engine::modules::neural_amp::PARAM_MODEL_PATH.to_string(),
        audio_engine::modules::neural_amp::PARAM_NAM_JSON.to_string(),
        "param_mod_id".to_string(),
        "param_id".to_string(),
        "target".to_string(),
        "target_addr".to_string(),
        "host".to_string(),
        "dest".to_string(),
        "path".to_string(),
        "address".to_string(),
        "addr".to_string(),
        "pattern".to_string(),
        "address_pattern".to_string(),
        "port".to_string(),
        "device".to_string(),
        "name".to_string(),
        "shm_path".to_string(),
        "segment".to_string(),
        "server".to_string(),
        "server_addr".to_string(),
        "cc".to_string(),
        "cc_number".to_string(),
        "bloom_intensity".to_string(),
        "transition".to_string(),
        "morph_mix".to_string(),
        "blend".to_string(),
        "shader".to_string(),
        "sdf".to_string(),
        "pixel_shader".to_string(),
        "sdf_shader".to_string(),
        "shader_wgsl".to_string(),
        "custom_wgsl".to_string(),
        "custom_hooks_tmpl".to_string(),
        "custom_has_2d".to_string(),
        "custom_has_sdf".to_string(),
        "warp".to_string(),
        "warp_mode".to_string(),
        "markers".to_string(),
        "bars".to_string(),
        "layers".to_string(),
        "quantize".to_string(),
        "overdub".to_string(),
        "record".to_string(),
        "play".to_string(),
    ]);
    names.extend(
        instrument_params::EXTENDED_INSTRUMENT_PARAMS
            .iter()
            .map(|s| (*s).to_string()),
    );

    names.sort();
    names.dedup();
    names
}

#[cfg(feature = "std")]
pub(crate) fn get_cached_valid_parameters() -> &'static [String] {
    &registry_snapshot_lock()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .valid_parameters
}

#[cfg(not(feature = "std"))]
pub(crate) fn get_cached_valid_parameters() -> &'static [String] {
    static PARAMS: spin::Once<Vec<String>> = spin::Once::new();
    PARAMS.call_once(build_universal_valid_parameters)
}

#[cfg(feature = "std")]
pub(crate) fn get_cached_valid_parameters_set() -> &'static hashbrown::HashSet<String> {
    &registry_snapshot_lock()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .valid_parameters_set
}

#[cfg(not(feature = "std"))]
pub(crate) fn get_cached_valid_parameters_set() -> &'static hashbrown::HashSet<String> {
    static SET: spin::Once<hashbrown::HashSet<String>> = spin::Once::new();
    SET.call_once(|| {
        get_cached_valid_parameters()
            .iter()
            .map(|s| s.to_ascii_lowercase())
            .collect()
    })
}

/// Parses an indexed plugin parameter key (`p0`, `p12`, `param_3`) into its numeric parameter ID.
#[must_use]
pub fn parse_plugin_param_id(param_name: &str) -> Option<u32> {
    let lower = param_name.trim().to_ascii_lowercase();
    let digits = lower
        .strip_prefix("param_")
        .or_else(|| lower.strip_prefix('p'))?;
    if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
        match digits.parse::<u32>() {
            Ok(id) => Some(id),
            Err(err) => {
                audio_engine::logging::warn!("Invalid plugin param id '{digits}': {err}");
                None
            }
        }
    } else {
        None
    }
}

/// Returns true if `param_name` is an indexed plugin parameter key (`p0`, `p12`, `param_3`).
#[must_use]
pub fn is_plugin_param_key(param_name: &str) -> bool {
    parse_plugin_param_id(param_name).is_some()
}

/// Checks whether a parameter name is a valid module or script-level parameter (case-insensitive).
#[must_use]
pub fn is_valid_module_parameter(param_name: &str) -> bool {
    if is_plugin_param_key(param_name) {
        return true;
    }
    if audio_engine::modules::plugin_host_common::resolve_default_plugin_param_name(param_name)
        .is_some()
    {
        return true;
    }
    get_cached_valid_parameters_set().contains(&param_name.to_ascii_lowercase())
}

/// Returns a list of known parameter names and aliases for a canonical module type,
/// derived dynamically from the `audio_engine` native `NodeDefinition` and module registry.
#[must_use]
pub fn get_valid_module_parameters(canonical_module: &str) -> Vec<String> {
    let canonical = resolve_canonical_module(canonical_module);
    let registry = module_registry();
    if registry.is_registered(&canonical) {
        let mut params: Vec<String> = registry
            .get_valid_parameters(&canonical)
            .into_iter()
            .map(|p| {
                crate::evaluator::constants::REMOVED_PARAM_SPELLINGS
                    .iter()
                    .find(|&&(r, _)| r.eq_ignore_ascii_case(&p))
                    .map_or(p, |&(_, canon)| canon.to_string())
            })
            .collect();
        for &(alias, _) in registry.get_parameter_aliases(&canonical) {
            let is_removed = crate::evaluator::constants::REMOVED_PARAM_SPELLINGS
                .iter()
                .any(|&(r, _)| r.eq_ignore_ascii_case(alias));
            if !is_removed && !params.iter().any(|p| p.eq_ignore_ascii_case(alias)) {
                params.push(alias.to_string());
            }
        }
        if params.is_empty() {
            params.push(PARAM_GAIN.to_string());
        }
        params.sort();
        params.dedup();
        return params;
    }
    get_cached_valid_parameters().to_vec()
}

/// Returns `true` if `param_name` is a valid parameter, input port, or bridge alias for
/// `canonical_module` (excluding Appendix B removed spellings).
#[must_use]
pub fn is_valid_param_for_canonical_module(canonical_module: &str, param_name: &str) -> bool {
    let trimmed = param_name.trim();
    if trimmed.is_empty() {
        return false;
    }
    if crate::evaluator::constants::REMOVED_PARAM_SPELLINGS
        .iter()
        .any(|&(r, _)| r.eq_ignore_ascii_case(trimmed))
    {
        return false;
    }
    let canonical = resolve_canonical_module(canonical_module);
    if canonical.eq_ignore_ascii_case("Voice") || canonical.eq_ignore_ascii_case("Vocal") {
        return instrument_params::is_valid_bridge_param_for_module(&canonical, trimmed);
    }
    let registry = module_registry();
    if !registry.is_registered(&canonical) {
        return is_valid_module_parameter(trimmed);
    }
    let lookup = if trimmed.eq_ignore_ascii_case("drv") {
        crate::evaluator::constants::PARAM_DRIVE
    } else {
        trimmed
    };
    let resolved = registry.resolve_parameter_name(&canonical, lookup);
    let reg_params = registry.get_valid_parameters(&canonical);
    if reg_params.iter().any(|rp| {
        rp.eq_ignore_ascii_case(lookup)
            || rp.eq_ignore_ascii_case(&resolved)
            || crate::evaluator::constants::REMOVED_PARAM_SPELLINGS
                .iter()
                .any(|&(r, canon)| r.eq_ignore_ascii_case(rp) && canon.eq_ignore_ascii_case(lookup))
    }) {
        return true;
    }
    if registry
        .get_parameter_aliases(&canonical)
        .iter()
        .any(|&(alias, _)| alias.eq_ignore_ascii_case(lookup))
    {
        return true;
    }
    if port_resolution::has_cached_module_parameter_name(&canonical, lookup, &resolved) {
        return true;
    }
    if canonical == MODULE_DRUM_MACHINE && drum_params::is_valid_dotted_drum_voice_param(trimmed) {
        return true;
    }
    instrument_params::is_valid_bridge_param_for_module(&canonical, lookup)
}

/// Validates all parameters provided in a module declaration or config.
#[must_use]
pub fn validate_node_parameters(
    mod_type: &str,
    params: &HashMap<String, serde_json::Value>,
    line: usize,
    col: usize,
) -> Vec<crate::types::Diagnostic> {
    let mut diags = Vec::new();
    for param_name in params.keys() {
        if !is_valid_param_for_canonical_module(mod_type, param_name) {
            let valid_params = get_valid_module_parameters(mod_type);
            let valid_sorted = valid_params.join(", ");
            diags.push(crate::types::Diagnostic::new(
                alloc::format!(
                    "Unrecognized parameter '{param_name}' for module '{mod_type}'. Valid parameters are: {valid_sorted}."
                ),
                line,
                col,
                "warning",
            ));
        }
    }
    diags
}

/// Validates that an automated parameter is valid for the target module type.
#[must_use]
pub fn validate_automation_parameter(
    mod_type: &str,
    param_name: &str,
    line: usize,
    col: usize,
) -> Option<crate::types::Diagnostic> {
    if is_valid_param_for_canonical_module(mod_type, param_name)
        || is_valid_module_parameter(param_name)
    {
        None
    } else {
        let valid_params = get_valid_module_parameters(mod_type);
        Some(crate::types::Diagnostic::new(
            alloc::format!(
                "Cannot automate parameter '{param_name}' on module '{mod_type}'. Available automatable parameters: {}.",
                valid_params.join(", ")
            ),
            line,
            col,
            "warning",
        ))
    }
}

/// Returns true if the given canonical module type is a non-audio control or utility module.
#[must_use]
pub fn is_control_or_utility_module(canonical_module: &str) -> bool {
    module_registry().is_control_or_utility(canonical_module)
}

/// Resolves a parameter name alias (e.g. `flutter` -> `flutter_depth`, `thresh` -> `threshold`)
/// for a given module type via the module registry.
#[must_use]
pub fn resolve_parameter_name(module_type: &str, param_name: &str) -> String {
    drum_params::resolve_fm_param_alias(module_type, param_name).map_or_else(
        || module_registry().resolve_parameter_name(module_type, param_name),
        str::to_string,
    )
}

/// Spellings of a linear amplitude factor (as opposed to a decibel amount).
const LINEAR_AMPLITUDE_PARAMS: [&str; 5] = ["gain", "vol", "volume", "level", "amp"];

/// Whether `param_name` on `module_type` is a linear amplitude factor rather than decibels.
///
/// Linear spellings are `gain`, `vol`, `volume`, `level` and `amp`; a parameter the engine
/// declares in decibels (EQ band gains, filter shelf gains) is never linear.
#[must_use]
pub fn is_linear_amplitude_param(module_type: &str, param_name: &str) -> bool {
    let name = param_name.trim();
    let canonical = resolve_canonical_module(module_type);
    let leaf = if canonical == MODULE_DRUM_MACHINE
        || module_type.trim().is_empty()
        || module_type == "MacroTarget"
    {
        drum_params::drum_param_leaf(name)
    } else {
        name
    };
    LINEAR_AMPLITUDE_PARAMS
        .iter()
        .any(|linear| linear.eq_ignore_ascii_case(leaf))
        && module_registry()
            .get_parameter_definition(&canonical, leaf)
            .is_none_or(|definition| {
                definition.unit_kind() != audio_engine::graph::ParamUnit::Decibels
            })
}

/// Normalizes a parameter value for a given module type and parameter name.
#[must_use]
pub const fn normalize_parameter_value(_module_type: &str, _param_name: &str, val: f64) -> f64 {
    val
}

/// Translates a runtime scalar parameter update into `(engine_param_name, scaled_f32_value)` pairs.
///
/// Applies the same alias mapping, `env_mod` scaling, `DrumMachine` per-pad routing/decay
/// normalization, and `ParamUnit::from_si` conversion as build-time `translate_node_parameters` (`F7.6`).
#[must_use]
pub fn translate_runtime_param_updates(
    canonical_module: &str,
    node_params: &HashMap<String, serde_json::Value>,
    param: &str,
    value: f64,
) -> Vec<(String, f32)> {
    const LADDER_UNITY_DRIVE: f64 = 1.0;
    const ZERO_DRIVE: f64 = 0.0;
    const WAVEGUIDE_BRIGHTNESS_MAX_HZ: f64 = 12_000.0;

    if canonical_module == MODULE_DRUM_MACHINE {
        let trimmed = param.trim();
        if trimmed == PARAM_MASTER_TUNE || trimmed.starts_with("pad") {
            return alloc::vec![(trimmed.to_string(), value as f32)];
        }
        return drum_params::translate_runtime_drum_param(node_params, trimmed, value);
    }
    let resolved_opt = resolve_automatable_parameter(canonical_module, param).or_else(|| {
        let fallback_alias = match param.trim() {
            PARAM_RES => Some(PARAM_RESONANCE),
            "lpf" | "cut" => Some(PARAM_CUTOFF),
            "drv" => Some(crate::evaluator::constants::PARAM_DRIVE),
            "position" if canonical_module == crate::types::constants::MODULE_WAVETABLE => {
                Some("morph")
            }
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
            "filter_env" => Some(crate::types::constants::PARAM_FILTER_ENV_AMOUNT),
            _ => None,
        };
        fallback_alias.and_then(|alias| resolve_automatable_parameter(canonical_module, alias))
    });

    let Some(resolved_param) = resolved_opt else {
        return Vec::new();
    };
    let raw_trimmed = param.trim();
    let effective_value = if canonical_module == "Waveguide" && raw_trimmed == PARAM_DECAY {
        wiring_and_params::scale_waveguide_decay_to_feedback(value)
    } else if canonical_module == "Waveguide"
        && raw_trimmed == PARAM_BRIGHTNESS
        && value > LADDER_UNITY_DRIVE
    {
        (value / WAVEGUIDE_BRIGHTNESS_MAX_HZ).clamp(ZERO_DRIVE, LADDER_UNITY_DRIVE)
    } else if canonical_module == crate::types::constants::MODULE_LADDER_FILTER
        && resolved_param == crate::evaluator::constants::PARAM_DRIVE
    {
        value.max(ZERO_DRIVE)
    } else if canonical_module == MODULE_POLY_SYNTH
        && matches!(raw_trimmed.to_ascii_lowercase().as_str(), "drive" | "drv")
    {
        wiring_and_params::scale_polysynth_drive_to_timbre(value)
    } else if canonical_module == MODULE_POLY_SYNTH
        && raw_trimmed.eq_ignore_ascii_case("saturation")
    {
        value.clamp(ZERO_DRIVE, LADDER_UNITY_DRIVE)
    } else {
        value
    };
    let scaled = wiring_and_params::scale_scalar_engine_parameter(
        canonical_module,
        &resolved_param,
        effective_value,
    );
    let mut updates = alloc::vec![(resolved_param.clone(), scaled)];
    wiring_and_params::append_runtime_companion_updates(
        canonical_module,
        node_params,
        &resolved_param,
        scaled,
        &mut updates,
    );
    updates
}

pub(crate) fn create_summing_submixer(
    chunk: &[&crate::types::AudioConnection],
    nodes: &mut HashMap<NodeId, SerializedNode>,
    wires: &mut Vec<SerializedWire>,
    name_to_node_id: &HashMap<String, NodeId>,
    name_to_canonical_module: &HashMap<String, String>,
) -> NodeId {
    let sub_mixer_id = generate_node_id();
    let mut mixer_params = HashMap::new();
    mixer_params.insert(PARAM_GAIN.to_string(), 1.0_f32);
    for ch_idx in 0..chunk.len() {
        mixer_params.insert(alloc::format!("gain{ch_idx}"), 1.0_f32);
    }
    nodes.insert(
        sub_mixer_id,
        SerializedNode {
            module_type: MODULE_MIXER.to_string(),
            parameters: mixer_params,
        },
    );
    for (ch_idx, conn) in chunk.iter().enumerate() {
        if let Some(&src_id) = name_to_node_id.get(&conn.source_id) {
            let src_module = name_to_canonical_module
                .get(&conn.source_id)
                .map_or("", String::as_str);
            let source_port = resolve_source_port(src_module, conn.source_port.as_deref());
            let mixer_in_port = alloc::format!("in{ch_idx}");
            wires.push(SerializedWire {
                source_node: src_id,
                source_port,
                target_node: sub_mixer_id,
                target_port: mixer_in_port,
            });
        }
    }
    sub_mixer_id
}

/// Converts a `Tona` `CompiledGraph` into an `audio_engine::persistence::SerializedGraph`.
#[must_use]
pub fn compile_to_serialized_graph(
    compiled: &CompiledGraph,
) -> (SerializedGraph, HashMap<String, NodeId>) {
    let mut nodes = HashMap::new();
    let mut name_to_node_id = HashMap::new();
    let mut name_to_canonical_module = HashMap::new();

    // Phase 1: Create DSP nodes with parameter translation
    create_dsp_nodes(
        compiled,
        &mut nodes,
        &mut name_to_node_id,
        &mut name_to_canonical_module,
    );

    // Phase 2: Ensure terminal sink nodes exist for "out"/"master" targets
    create_terminal_sinks(
        compiled,
        &mut nodes,
        &mut name_to_node_id,
        &mut name_to_canonical_module,
    );

    // Phase 3: Process modulation connections into SerializedWire entries
    let modulation_wires = wire_modulation(
        compiled,
        &mut nodes,
        &name_to_node_id,
        &name_to_canonical_module,
    );

    // Phase 4: Deduplicate audio connections and insert summing mixers where needed
    let mut wires = deduplicate_and_wire_audio(
        compiled,
        &mut nodes,
        &name_to_node_id,
        &name_to_canonical_module,
    );

    wires.extend(modulation_wires);

    (SerializedGraph { nodes, wires }, name_to_node_id)
}

/// Phase 1: Create DSP nodes for each instrument/effect declared in the script.
///
/// Resolves module aliases, translates parameter names, handles waveform mapping,
/// drum parameter translation, and default cutoff injection.
pub(crate) fn create_dsp_nodes(
    compiled: &CompiledGraph,
    nodes: &mut HashMap<NodeId, SerializedNode>,
    name_to_node_id: &mut HashMap<String, NodeId>,
    name_to_canonical_module: &mut HashMap<String, String>,
) {
    let mut sorted_nodes: Vec<_> = compiled.nodes.iter().collect();
    sorted_nodes.sort_by(|a, b| a.0.cmp(b.0));
    for (name, config) in sorted_nodes {
        let node_id = generate_node_id();
        name_to_node_id.insert(name.clone(), node_id);
        let mut canonical_module = resolve_canonical_module(&config.module_type);
        let mut topology_override = None;
        if let Some((target_mod, fid)) = module_resolution::resolve_node_filter_topology(
            &canonical_module,
            &config.params,
            Some(name),
        ) {
            canonical_module = target_mod.to_string();
            topology_override = Some(fid);
        }
        name_to_canonical_module.insert(name.clone(), canonical_module.clone());

        let mut parameters = if canonical_module == MODULE_DRUM_MACHINE {
            let mut drum_params = HashMap::new();
            translate_drum_params_from_config(&config.params, &mut drum_params);
            drum_params
                .entry(PARAM_GAIN.to_string())
                .or_insert(DEFAULT_RAW_DRUM_HEADROOM_GAIN);
            drum_params
        } else {
            translate_node_parameters(config, &canonical_module)
        };
        if let Some(fid) = topology_override {
            parameters.insert(PARAM_FILTER_TYPE.to_string(), fid);
            parameters.remove(PARAM_TYPE);
            parameters.remove(PARAM_MODE);
        }
        if canonical_module == "LowPass" {
            parameters.entry("slope".to_string()).or_insert(12.0);
        }

        if canonical_module == MODULE_POLY_SYNTH || is_plugin_or_synth_alias(&canonical_module) {
            let patch = parameters
                .get(PARAM_WAVEFORM)
                .or_else(|| parameters.get(PARAM_OSC1_WAVEFORM))
                .copied()
                .and_then(PolySynthPatch::from_f32)
                .unwrap_or(PolySynthPatch::Saw);
            if let Some(&det) = parameters.get(PARAM_DETUNE) {
                parameters.entry("osc_detune".to_string()).or_insert(det);
            }
            if let Some(&drv) = parameters.get("drive") {
                parameters.entry("timbre".to_string()).or_insert(drv);
            }
            let default_cutoff = if canonical_module == crate::types::constants::MODULE_CLAP {
                parameters
                    .entry(PARAM_RESONANCE.to_string())
                    .or_insert(0.35);
                2200.0
            } else if canonical_module == crate::types::constants::MODULE_VST3 {
                parameters
                    .entry(PARAM_RESONANCE.to_string())
                    .or_insert(0.40);
                1800.0
            } else {
                wiring_and_params::poly_synth_patch_default_cutoff_hz(patch)
            };
            for (param, default_val) in [
                (PARAM_ATTACK, patch.default_attack()),
                (PARAM_DECAY, patch.default_decay()),
                (PARAM_SUSTAIN, patch.default_sustain()),
                (PARAM_RELEASE, patch.default_release()),
                (PARAM_CUTOFF, default_cutoff),
            ] {
                parameters.entry(param.to_string()).or_insert(default_val);
            }
        } else if canonical_module == MODULE_SYNTH {
            parameters
                .entry(PARAM_CUTOFF.to_string())
                .or_insert(DEFAULT_CUTOFF_HZ);
            parameters.entry(PARAM_ENV_MOD.to_string()).or_insert(0.0);
        } else if canonical_module == crate::types::constants::MODULE_SAMPLER {
            if config
                .params
                .get(PARAM_TYPE)
                .and_then(serde_json::Value::as_str)
                == Some("sample")
            {
                parameters.entry(PARAM_RELEASE.to_string()).or_insert(
                    crate::evaluator::audio_tracks::AUDIO_TRACK_DECLICK_RELEASE_SECS as f32,
                );
            }
            if let Some(warp_str) = config
                .params
                .get("warp")
                .and_then(serde_json::Value::as_str)
            {
                let warp_mode = crate::evaluator::audio_tracks::WarpMode::parse(warp_str);
                let clip_bpm = config
                    .params
                    .get("bpm")
                    .or_else(|| config.params.get("source_bpm"))
                    .and_then(serde_json::Value::as_f64)
                    .filter(|&b| b > 1.0);
                if warp_mode != crate::evaluator::audio_tracks::WarpMode::Off
                    && let Some(cb) = clip_bpm
                {
                    let rate = compiled.bpm.max(1.0) / cb;
                    if (rate - 1.0).abs() > 1.0e-4 {
                        parameters
                            .entry("time_stretch".to_string())
                            .or_insert_with(|| warp_mode.sampler_time_stretch_param());
                        parameters
                            .entry("warp_speed".to_string())
                            .or_insert((rate as f32).clamp(0.1, 4.0));
                    }
                }
            }
        }

        nodes.insert(
            node_id,
            SerializedNode {
                module_type: canonical_module,
                parameters,
            },
        );
    }
}

pub mod drum_params;
pub(crate) use drum_params::translate_drum_params_from_config;
pub use drum_params::{drum_type_to_pad_index, normalize_brightness_hz, normalize_decay_ms};
pub mod input_routing;
pub use input_routing::{
    AudioInputRoute, AudioInputRouteError, InputRouteExtractReport, InputRouteExtractStatus,
    MAX_AUDIO_INPUT_CHANNELS,
};
pub mod instrument_params;
pub(crate) mod missing_plugin_placeholder;
pub(crate) mod modulation_mapping;
pub(crate) mod module_resolution;
mod port_resolution;
pub mod tonarack_subgraph;
use self::module_resolution::is_plugin_or_synth_alias;
pub use self::{
    module_resolution::{
        FilterResponseFamily, chain_device_signature, closest_module_name, create_audio_module,
        create_plugin_audio_module, create_plugin_audio_module_with_patch,
        create_plugin_audio_module_with_policy, get_module_description, is_bus_constructor,
        is_known_audio_module, resolve_canonical_module, resolve_canonical_module_cow,
        resolve_filter_topology_with_family, resolve_node_filter_topology, unknown_module_message,
        validate_module_type, waveform_for_callee,
    },
    port_resolution::{
        cached_module_definition, resolve_automatable_parameter, resolve_modulation_target_port,
        resolve_named_input_port, resolve_source_port, resolve_target_port,
    },
    tonarack_subgraph::TonaRackSubgraphNode,
};
pub(crate) mod wiring_and_params;
pub(crate) use self::wiring_and_params::default_spawned_node_param_si;
use self::wiring_and_params::{
    create_terminal_sinks, deduplicate_and_wire_audio, translate_node_parameters, wire_modulation,
};
pub use self::wiring_and_params::{
    resolve_video_out_tag_value, scale_ladder_filter_drive, scale_polysynth_drive_to_timbre,
    scale_scalar_engine_parameter,
};

#[cfg(test)]
mod tests;
