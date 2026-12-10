//! Module-name resolution: maps script module names, shorthands and aliases onto canonical
//! `audio_engine` module names, and validates unknown module types.

use alloc::{
    boxed::Box,
    string::{String, ToString},
};

use audio_engine::{graph::GraphNode, modules::poly_synth::PolySynthNode};
use hashbrown::HashMap;

use super::module_registry;
use crate::types::constants::{
    MODULE_AMPLIFIER, MODULE_CLAP, MODULE_DRUM_MACHINE, MODULE_MASTER_BUS, MODULE_MIXER, NODE_CLAP,
    PARAM_FILTER_TYPE, PARAM_MODE, PARAM_TYPE, SEVERITY_WARNING, WAVE_PULSE, WAVE_SAW, WAVE_SINE,
    WAVE_SQUARE, WAVE_TRIANGLE,
};

/// Constructor names that instantiate a multi-track summing bus or layer (`Bus(a, b, ...)`).
const BUS_CONSTRUCTOR_NAMES: &[&str] = &["bus", "group", "layer", "rack"];
/// Shorthand constructor alias for a supersaw `PolySynth`.
const CALLEE_SUPERSAW: &str = "supersaw";
const WAVE_TINE_PIANO: &str = "tine_piano";
const CALLEE_TINE_PIANO: &str = "tinepiano";
const CALLEE_ELECTRIC_PIANO: &str = "electricpiano";
const CALLEE_ELECTRIC_PIANO_SNAKE: &str = "electric_piano";
const CALLEE_EPIANO: &str = "epiano";
const CALLEE_KEYS: &str = "keys";
const WAVE_PIANO: &str = "piano";
const CALLEE_GRANDPIANO: &str = "grandpiano";
const WAVE_ACCORDION: &str = "accordion";

/// True when `callee` is a summing bus/group/layer/rack constructor (`Bus(...)`, `Layer(...)`).
#[must_use]
pub fn is_bus_constructor(callee: &str) -> bool {
    let trimmed = callee.trim();
    BUS_CONSTRUCTOR_NAMES
        .iter()
        .any(|name| trimmed.eq_ignore_ascii_case(name))
}

/// Returns the default `PolySynth` waveform for a waveform-named constructor (`Saw`, `Sine`,
/// `Square`, `Pulse`, `Triangle`, `Supersaw`, `TinePiano`, `Piano`), or `None` for any other constructor.
#[must_use]
pub fn waveform_for_callee(callee: &str) -> Option<&'static str> {
    let trimmed = callee.trim();
    if trimmed.eq_ignore_ascii_case(WAVE_SAW) || trimmed.eq_ignore_ascii_case(CALLEE_SUPERSAW) {
        Some(WAVE_SAW)
    } else if trimmed.eq_ignore_ascii_case(WAVE_SINE) {
        Some(WAVE_SINE)
    } else if trimmed.eq_ignore_ascii_case(WAVE_SQUARE) || trimmed.eq_ignore_ascii_case(WAVE_PULSE)
    {
        Some(WAVE_PULSE)
    } else if trimmed.eq_ignore_ascii_case(WAVE_TRIANGLE) {
        Some(WAVE_TRIANGLE)
    } else if trimmed.eq_ignore_ascii_case(WAVE_TINE_PIANO)
        || trimmed.eq_ignore_ascii_case(CALLEE_TINE_PIANO)
        || trimmed.eq_ignore_ascii_case(CALLEE_ELECTRIC_PIANO)
        || trimmed.eq_ignore_ascii_case(CALLEE_ELECTRIC_PIANO_SNAKE)
        || trimmed.eq_ignore_ascii_case(CALLEE_EPIANO)
        || trimmed.eq_ignore_ascii_case(CALLEE_KEYS)
    {
        Some(WAVE_TINE_PIANO)
    } else if trimmed.eq_ignore_ascii_case(WAVE_PIANO)
        || trimmed.eq_ignore_ascii_case(CALLEE_GRANDPIANO)
    {
        Some(WAVE_PIANO)
    } else if matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "organ" | "tonewheel" | "tonewheelorgan"
    ) {
        Some(WAVE_ACCORDION)
    } else {
        None
    }
}

/// Zero-allocation fast path resolving any registered module name or alias to its canonical
/// `&'static str`, allocating only for unregistered legacy fallback names.
#[must_use]
pub fn resolve_canonical_module_cow(mod_type: &str) -> alloc::borrow::Cow<'static, str> {
    let trimmed = mod_type.trim();
    // The drum voice `clap` collides case-insensitively with the CLAP plugin host module
    // (`Clap`). Plugin hosting is selected explicitly (`Clap("path")`, `clap_plugin`), so
    // every other spelling of `clap` is the drum voice.
    if trimmed.eq_ignore_ascii_case(NODE_CLAP) && trimmed != MODULE_CLAP {
        return alloc::borrow::Cow::Borrowed(MODULE_DRUM_MACHINE);
    }
    if let Some(canonical) = module_registry().resolve_canonical_name(trimmed) {
        return alloc::borrow::Cow::Borrowed(canonical);
    }
    alloc::borrow::Cow::Owned(resolve_canonical_module_slow(trimmed))
}

/// Resolves any module string (exact, case-insensitive, `snake_case`, display label, or shorthand
/// alias) to its canonical `audio_engine` module name via the dynamic `ModuleRegistry`.
#[must_use]
pub fn resolve_canonical_module(mod_type: &str) -> String {
    resolve_canonical_module_cow(mod_type).into_owned()
}

fn resolve_canonical_module_slow(trimmed: &str) -> String {
    let compact: String = trimmed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if !compact.is_empty() {
        if let Some(canonical) = module_registry().resolve_canonical_name(&compact) {
            return canonical.to_string();
        }
        let lower = compact.to_ascii_lowercase();
        let mapped = match lower.as_str() {
            "spacereverb" | "hallreverb" | "roomreverb" | "platereverb" | "convolutionreverb"
            | "convolution_reverb" => Some("Reverb"),
            "stereodelay" | "echodelay" => Some("Delay"),
            "pingpongdelay" | "pingpong" => Some("PingPongDelay"),
            "masterlimiter" | "brickwalllimiter" => Some("Limiter"),
            "eqeight" | "parametriceq" | "3bandeq" | "threebandeq" => Some("Eq"),
            "noisegate" => Some("Gate"),
            "drivedistortion" | "driveanddistortion" => Some("Distortion"),
            "tapesaturation" | "tapewarmth" => Some("TapeEffect"),
            "ladderlpf" | "lpf" => Some("LadderFilter"),
            "hpf" => Some("HighPass"),
            "bpf" | "bandpass" | "band_pass" | "notch" | "bandreject" | "band_reject" => {
                Some("ZdfFilter")
            }
            "deess" | "de_ess" | "deesser" => Some("DeEsser"),
            "sidechaincomp" | "sidechaincompressor" => Some("Compressor"),
            "stereochorus" => Some("Chorus"),
            "wid" => Some("StereoImager"),
            "drumrack" | "subdrumcore" | "studiodrumkit" => Some(MODULE_DRUM_MACHINE),
            "livelooper" => Some("LiveLooper"),
            "wavetablesynth" => Some("Wavetable"),
            "organ" | "tonewheel" | "tonewheelorgan" | "acid" | "grandpiano" | "piano"
            | "clavinet" | "tinepiano" | "tine_piano" | "electricpiano" | "electric_piano"
            | "reedpiano" | "reed_piano" | "epiano" | "acidbass" | "subbass" | "bass" | "sub"
            | "pluck" | "arp" | "arpeggio" | "lead" | "supersaw" | "pad" | "strings"
            | "atmosphere" | "square" => Some("PolySynth"),
            _ => None,
        };
        if let Some(name) = mapped {
            return name.to_string();
        }
        return compact;
    }
    trimmed.to_string()
}

/// Checks if a given module name or alias is recognized in the dynamic `audio_engine` module registry.
#[must_use]
pub fn is_known_audio_module(mod_type: &str) -> bool {
    let trimmed = mod_type.trim();
    module_registry().is_registered(trimmed)
        || module_registry().is_registered(&resolve_canonical_module(trimmed))
}

/// Returns the rich documentation description for a canonical audio module.
#[must_use]
pub fn get_module_description(canonical_module: &str) -> &'static str {
    let registry = module_registry();
    for desc in registry.get_registered_modules() {
        if desc.name == canonical_module {
            return desc.description;
        }
    }
    "Native high-performance DSP audio node."
}

/// Returns the canonical user-facing `PascalCase` constructor name closest (by edit distance) to
/// `target`, for "did you mean" hints.
///
/// Considers every public registered module, its constructor aliases (canonicalized to `PascalCase`,
/// e.g. `BassSynth` instead of lowercase `basssynth`), and standard-library instrument presets,
/// while excluding internal modules (`FrozenTrack`, `__*`) and mapping removed Appendix B spellings.
#[must_use]
pub fn closest_module_name(target: &str) -> Option<String> {
    let trimmed = target.trim();
    let lower = trimmed.to_ascii_lowercase();
    let mut best: Option<(usize, bool, String)> = None;

    let mut consider = |raw_match: &str, canonical_display: String, is_primary: bool| {
        if canonical_display.is_empty()
            || crate::completion::is_hidden_internal_symbol(&canonical_display)
        {
            return;
        }
        let dist =
            crate::evaluator::Evaluator::levenshtein_dist(&lower, &raw_match.to_ascii_lowercase())
                .min(crate::evaluator::Evaluator::levenshtein_dist(
                    &lower,
                    &canonical_display.to_ascii_lowercase(),
                ));
        let rank_new = (dist, !is_primary, canonical_display.len());
        let should_replace = match &best {
            None => true,
            Some((best_dist, best_primary_flag, best_name)) => {
                let rank_old = (*best_dist, !*best_primary_flag, best_name.len());
                rank_new < rank_old
                    || (rank_new == rank_old && canonical_display.as_str() < best_name.as_str())
            }
        };
        if should_replace {
            best = Some((dist, is_primary, canonical_display));
        }
    };

    for descriptor in module_registry().get_registered_modules() {
        if crate::completion::is_hidden_internal_symbol(descriptor.name) {
            continue;
        }
        if let Some(primary) = crate::completion::canonicalize_constructor_spelling(
            descriptor.name,
            Some(descriptor.name),
        ) {
            consider(descriptor.name, primary, true);
        }
        for alias in descriptor.effective_aliases() {
            if let Some(canonical_alias) =
                crate::completion::canonicalize_constructor_spelling(&alias, Some(descriptor.name))
            {
                consider(&alias, canonical_alias, false);
            }
        }
    }

    for entry in crate::stdlib::catalog() {
        if entry.kind == crate::stdlib::StdlibEntryKind::Instrument
            && !crate::completion::is_hidden_internal_symbol(&entry.name)
            && entry.name.starts_with(|c: char| c.is_ascii_uppercase())
        {
            consider(&entry.name, entry.name.clone(), true);
        }
    }

    best.map(|(_, _, name)| name)
}

/// The diagnostic message for a module name the registry does not know.
#[must_use]
pub fn unknown_module_message(mod_type: &str, suggestion: Option<&str>) -> String {
    match suggestion {
        Some(suggestion) => alloc::format!(
            "Unknown audio module '{mod_type}'; did you mean '{suggestion}'? {UNKNOWN_MODULE_HINT}"
        ),
        None => alloc::format!("Unknown audio module '{mod_type}'. {UNKNOWN_MODULE_HINT}"),
    }
}

/// Where the full module list lives, appended to unknown-module diagnostics.
const UNKNOWN_MODULE_HINT: &str = "All modules are listed in docs/reference/modules.md.";

/// Validates that a module type is registered and returns a Diagnostic if not found.
#[must_use]
pub fn validate_module_type(
    mod_type: &str,
    line: usize,
    col: usize,
) -> Option<crate::types::Diagnostic> {
    if is_known_audio_module(mod_type) {
        None
    } else {
        Some(crate::types::Diagnostic::new(
            unknown_module_message(mod_type, closest_module_name(mod_type).as_deref()),
            line,
            col,
            SEVERITY_WARNING,
        ))
    }
}

/// Parameters shown in a chain-device signature; the full order is in the module reference.
const CHAIN_SIGNATURE_PARAM_LIMIT: usize = 3;

/// The chain-device call signature of a registered effect module.
///
/// Derived from the registry (SPEC §8.2): `.reverb(mix, decay:, damping:)` — the device spelling,
/// the first declared parameter as the positional argument, then the next parameters by name.
/// Returns `None` for generators (they are sources, not chain devices) and unknown modules.
#[must_use]
pub fn chain_device_signature(canonical_module: &str) -> Option<String> {
    let registry = module_registry();
    if registry.is_generator(canonical_module) {
        return None;
    }
    let descriptor = registry
        .get_registered_modules()
        .iter()
        .find(|descriptor| descriptor.name == canonical_module)?;
    let params = registry.get_positional_parameters(canonical_module);
    let mut shown = params.iter().take(CHAIN_SIGNATURE_PARAM_LIMIT);
    let arguments = shown.next().map_or_else(String::new, |positional| {
        core::iter::once(positional.clone())
            .chain(shown.map(|named| alloc::format!("{named}:")))
            .collect::<alloc::vec::Vec<_>>()
            .join(", ")
    });
    Some(alloc::format!(
        ".{device}({arguments})",
        device = descriptor.snake_case_name()
    ))
}

const DEFAULT_POLY_SYNTH_VOICES: usize = 16;

/// Scoped RAII guard executing `f` with server-side native/WASM plugin loading and filesystem
/// plugin-path existence probing disabled on the current thread.
#[cfg(all(
    feature = "server",
    feature = "std",
    not(target_arch = "wasm32"),
    feature = "all_modules"
))]
pub fn with_server_plugin_sandbox<R, F: FnOnce() -> R>(f: F) -> R {
    audio_engine::modules::plugin_host_common::with_plugin_daemon_sandbox(f)
}

#[cfg(all(
    feature = "server",
    feature = "std",
    not(all(not(target_arch = "wasm32"), feature = "all_modules"))
))]
std::thread_local! {
    static FALLBACK_SANDBOX_DEPTH: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

/// Scoped RAII guard executing `f` with server-side plugin loading disabled on server builds
/// without `plugin_host_common`.
#[cfg(all(
    feature = "server",
    feature = "std",
    not(all(not(target_arch = "wasm32"), feature = "all_modules"))
))]
pub fn with_server_plugin_sandbox<R, F: FnOnce() -> R>(f: F) -> R {
    struct Guard;
    impl Drop for Guard {
        fn drop(&mut self) {
            FALLBACK_SANDBOX_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
        }
    }
    FALLBACK_SANDBOX_DEPTH.with(|d| d.set(d.get().saturating_add(1)));
    let _guard = Guard;
    f()
}

/// Returns `true` when [`with_server_plugin_sandbox`] is active on the current thread.
#[cfg(all(feature = "std", not(target_arch = "wasm32"), feature = "all_modules"))]
#[must_use]
pub fn is_server_plugin_sandbox_active() -> bool {
    audio_engine::modules::plugin_host_common::is_plugin_daemon_sandbox_active()
}

/// Returns `true` when [`with_server_plugin_sandbox`] is active on server builds without `plugin_host_common`.
#[cfg(all(
    feature = "server",
    feature = "std",
    not(all(not(target_arch = "wasm32"), feature = "all_modules"))
))]
#[must_use]
pub fn is_server_plugin_sandbox_active() -> bool {
    FALLBACK_SANDBOX_DEPTH.with(|d| d.get() > 0)
}

/// Returns `false` on non-server WASM / `no_std` builds where server sandboxing is not present.
#[cfg(not(any(
    all(feature = "std", not(target_arch = "wasm32"), feature = "all_modules"),
    all(
        feature = "server",
        feature = "std",
        not(all(not(target_arch = "wasm32"), feature = "all_modules"))
    )
)))]
#[must_use]
pub const fn is_server_plugin_sandbox_active() -> bool {
    false
}

/// Returns `true` if `name` refers to a native dynamic-library or Wasmtime plugin module that
/// must never execute untrusted binaries inside `tona-server`.
#[must_use]
pub fn is_sandboxed_external_plugin_module(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "sandboxedvst3"
            | "sandboxed_vst3"
            | "vst3"
            | "vst"
            | "vst3plugin"
            | "vst3_plugin"
            | "clap"
            | "clapplugin"
            | "clap_plugin"
            | "claphost"
            | "clap_host"
            | "audiounit"
            | "audio_unit"
            | "au"
            | "auplugin"
            | "au_plugin"
            | "wasmdsp"
            | "wasm_dsp"
            | "wasm"
            | "wasmplugin"
            | "wasm_plugin"
            | "lv2"
            | "ara"
            | "plugin"
            | "externalplugin"
            | "external_plugin"
    )
}

fn create_sandboxed_plugin_fallback(canonical_name: &str) -> Box<dyn GraphNode> {
    let lower = canonical_name.trim().to_ascii_lowercase();
    audio_engine::logging::warn!(
        "Server plugin sandbox blocked native/WASM plugin module '{canonical_name}'; substituting safe internal node"
    );
    if matches!(
        lower.as_str(),
        "wasmdsp" | "wasm_dsp" | "wasm" | "wasmplugin" | "wasm_plugin"
    ) && let Some(amp) = module_registry().create_node(MODULE_AMPLIFIER)
    {
        return amp;
    }
    Box::new(PolySynthNode::new(DEFAULT_POLY_SYNTH_VOICES))
}

/// True when `name` is an external plugin host or keyboard-synth alias falling back to `PolySynth`.
#[must_use]
pub fn is_plugin_or_synth_alias(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "clap"
            | "vst3"
            | "vst"
            | "sandboxedvst3"
            | "sandboxed_vst3"
            | "clapplugin"
            | "clap_plugin"
            | "vst3plugin"
            | "vst3_plugin"
            | "plugin"
            | "externalplugin"
            | "external_plugin"
            | "tine_piano"
            | "tinepiano"
            | "electric_piano"
            | "electricpiano"
            | "epiano"
    )
}

/// Instantiates an `audio_engine` native DSP `GraphNode` corresponding to a canonical type name.
#[must_use]
pub fn create_audio_module(canonical_name: &str) -> Box<dyn GraphNode> {
    #[cfg(target_arch = "wasm32")]
    if is_plugin_or_synth_alias(canonical_name) {
        return Box::new(PolySynthNode::new(DEFAULT_POLY_SYNTH_VOICES));
    }
    if is_server_plugin_sandbox_active() && is_sandboxed_external_plugin_module(canonical_name) {
        return create_sandboxed_plugin_fallback(canonical_name);
    }
    if let Some(node) = module_registry().create_node(canonical_name) {
        return node;
    }
    if (canonical_name.eq_ignore_ascii_case(MODULE_MASTER_BUS)
        || canonical_name.eq_ignore_ascii_case(MODULE_MIXER))
        && let Some(node) = module_registry().create_node(MODULE_AMPLIFIER)
    {
        return node;
    }
    if is_plugin_or_synth_alias(canonical_name) {
        return Box::new(PolySynthNode::new(DEFAULT_POLY_SYNTH_VOICES));
    }
    audio_engine::logging::warn!(
        "Unknown module type '{canonical_name}', falling back to PolySynth"
    );
    Box::new(PolySynthNode::new(DEFAULT_POLY_SYNTH_VOICES))
}

/// Instantiates an `audio_engine` `GraphNode`, forwarding `plugin_path` for VST3, CLAP, or Convolution IRs.
///
/// When `is_server_plugin_sandbox_active` is `true`, refuses to instantiate any native
/// `Vst3`/`Clap`/`AudioUnit` daemon or `WasmDsp` binary and returns a safe in-process fallback.
#[must_use]
pub fn create_plugin_audio_module(
    canonical_name: &str,
    plugin_path: Option<&str>,
) -> Box<dyn GraphNode> {
    create_plugin_audio_module_with_patch(canonical_name, plugin_path, None)
}

/// Instantiates an `audio_engine` `GraphNode`, executing an in-process [`super::TonaRackSubgraphNode`]
/// when `patch_json` is supplied (on both Web and native/offline renderers) or when hosting
/// `TonaRack` on `wasm32`.
#[must_use]
pub fn create_plugin_audio_module_with_patch(
    canonical_name: &str,
    plugin_path: Option<&str>,
    patch_json: Option<&str>,
) -> Box<dyn GraphNode> {
    create_plugin_audio_module_with_policy(canonical_name, plugin_path, patch_json, None, false)
}

/// Instantiates an `audio_engine` `GraphNode` with an explicit missing-capability policy.
///
/// Applies `MissingPluginPlaceholderNode` when an external native plugin node was compiled under
/// `--missing=ignore` (silence sink on all hosts) or `--missing=replace` (dry bypass for inline
/// effects).
#[must_use]
pub fn create_plugin_audio_module_with_policy(
    canonical_name: &str,
    plugin_path: Option<&str>,
    patch_json: Option<&str>,
    missing_policy: Option<crate::capabilities::MissingPolicy>,
    has_audio_in: bool,
) -> Box<dyn GraphNode> {
    use super::missing_plugin_placeholder::{
        MissingPluginPlaceholderMode, MissingPluginPlaceholderNode,
    };
    use crate::capabilities::MissingPolicy;

    let clean_patch = patch_json.map(str::trim).filter(|s| !s.is_empty());
    let is_tonarack_ref =
        plugin_path.is_some_and(tona_studio_protocol::params::is_tonarack_plugin_reference);
    if is_plugin_or_synth_alias(canonical_name)
        && (clean_patch.is_some() || (cfg!(target_arch = "wasm32") && is_tonarack_ref))
    {
        return Box::new(super::tonarack_subgraph::TonaRackSubgraphNode::new(
            clean_patch,
        ));
    }
    if is_plugin_or_synth_alias(canonical_name)
        && !is_tonarack_ref
        && missing_policy == Some(MissingPolicy::Ignore)
    {
        return Box::new(MissingPluginPlaceholderNode::new(
            canonical_name,
            MissingPluginPlaceholderMode::Silence,
        ));
    }
    if is_plugin_or_synth_alias(canonical_name)
        && !is_tonarack_ref
        && missing_policy == Some(MissingPolicy::Replace)
        && has_audio_in
    {
        return Box::new(MissingPluginPlaceholderNode::new(
            canonical_name,
            MissingPluginPlaceholderMode::Bypass,
        ));
    }
    if is_server_plugin_sandbox_active() && is_sandboxed_external_plugin_module(canonical_name) {
        return create_sandboxed_plugin_fallback(canonical_name);
    }
    if canonical_name.eq_ignore_ascii_case(audio_engine::modules::names::MODULE_NEURAL_AMP) {
        let mut node = audio_engine::modules::neural_amp::NeuralAmpNode::default();
        if let Some(json) = clean_patch {
            if let Err(err) = node.load_nam_json(plugin_path.map(str::to_string), json) {
                tracing::warn!("NeuralAmp failed to parse inline patch_json: {err}");
            }
        } else if let Some(raw_path) = plugin_path
            && !raw_path.trim().is_empty()
        {
            #[cfg(feature = "std")]
            {
                let resolved =
                    match crate::asset_resolver::resolve_relative_model_path(raw_path, None) {
                        Ok(path) => path,
                        Err(searched) => {
                            tracing::debug!(
                                searched = ?searched,
                                raw_path,
                                "NeuralAmp relative model path fallback to raw path"
                            );
                            raw_path.to_string()
                        }
                    };
                node.set_string_parameter_impl(
                    audio_engine::modules::neural_amp::PARAM_MODEL_PATH,
                    &resolved,
                );
            }
            #[cfg(not(feature = "std"))]
            {
                node.set_string_parameter_impl(
                    audio_engine::modules::neural_amp::PARAM_MODEL_PATH,
                    raw_path,
                );
            }
        }
        return Box::new(node);
    }
    #[cfg(feature = "convolution-ir")]
    if canonical_name.eq_ignore_ascii_case("Convolution")
        && let Some(ir_path) = plugin_path
        && let Some(ir_samples) =
            crate::runtime::sampler_loader::load_impulse_response_samples(ir_path)
    {
        return Box::new(
            audio_engine::modules::convolution::ConvolutionNode::new_with_ir(&ir_samples),
        );
    }
    #[cfg(target_arch = "wasm32")]
    if is_plugin_or_synth_alias(canonical_name) {
        return Box::new(PolySynthNode::new(DEFAULT_POLY_SYNTH_VOICES));
    }
    if is_server_plugin_sandbox_active()
        && let Some(resolved) = module_registry().resolve_canonical_name(canonical_name)
        && is_sandboxed_external_plugin_module(resolved)
    {
        return create_sandboxed_plugin_fallback(resolved);
    }
    if let Some(node) = module_registry().create_plugin_node(canonical_name, plugin_path) {
        return node;
    }
    create_audio_module(canonical_name)
}

const FILTER_ID_LP: f32 = 0.0;
const FILTER_ID_HP: f32 = 1.0;
const FILTER_ID_BP: f32 = 2.0;
const FILTER_ID_NOTCH: f32 = 3.0;
const FILTER_ID_LADDER12: f32 = 4.0;
const FILTER_ID_ZDF_LADDER24_OR_LP18: f32 = 5.0;
const FILTER_ID_SALLEN_KEY_LP: f32 = 6.0;
const FILTER_ID_SALLEN_KEY_HP: f32 = 7.0;
const FILTER_ID_DIODE_LP: f32 = 8.0;
const FILTER_ID_SVF_MORPH: f32 = 9.0;
const FILTER_FAMILY_ID_TOL: f64 = 0.1;

/// Passband/stopband response family of a filter chain stage or standalone filter node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterResponseFamily {
    LowPass,
    HighPass,
    BandPass,
    Notch,
    Unspecified,
}

impl FilterResponseFamily {
    /// Infers the filter response family from a chain method or module alias (`lpf`, `hpf`, `bpf`, `notch`).
    #[must_use]
    pub fn from_stage_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "lpf" | "lowpass" | "low_pass" => Self::LowPass,
            "hpf" | "highpass" | "high_pass" => Self::HighPass,
            "bpf" | "bandpass" | "band_pass" => Self::BandPass,
            "notch" | "bandreject" | "band_reject" | "brf" => Self::Notch,
            _ => Self::Unspecified,
        }
    }

    /// Infers the filter response family from the node's canonical module, existing numeric `filter_type`,
    /// or synthesized stage ID (`_bpf_`, `_notch_`, `_hpf_`, `_lpf_`).
    #[must_use]
    pub fn from_module_and_params(
        canonical_module: &str,
        existing_ft: Option<f64>,
        node_id_hint: Option<&str>,
    ) -> Self {
        if let Some(id) = node_id_hint {
            let low = id.to_ascii_lowercase();
            if low.contains("_bpf_")
                || low.contains("_bandpass_")
                || low.contains("_band_pass_")
                || low.starts_with("bpf_")
                || low.starts_with("bandpass_")
                || low.starts_with("band_pass_")
            {
                return Self::BandPass;
            }
            if low.contains("_notch_")
                || low.contains("_bandreject_")
                || low.contains("_band_reject_")
                || low.starts_with("notch_")
                || low.starts_with("bandreject_")
                || low.starts_with("band_reject_")
                || low.starts_with("brf_")
            {
                return Self::Notch;
            }
            if low.contains("_hpf_")
                || low.contains("_highpass_")
                || low.contains("_high_pass_")
                || low.starts_with("hpf_")
                || low.starts_with("highpass_")
            {
                return Self::HighPass;
            }
            if low.contains("_lpf_")
                || low.contains("_lowpass_")
                || low.contains("_low_pass_")
                || low.starts_with("lpf_")
                || low.starts_with("lowpass_")
            {
                return Self::LowPass;
            }
        }
        if canonical_module == "HighPass" {
            return Self::HighPass;
        }
        if canonical_module == "LowPass" {
            return Self::LowPass;
        }
        if let Some(ft) = existing_ft {
            if (ft - f64::from(FILTER_ID_BP)).abs() < FILTER_FAMILY_ID_TOL {
                return Self::BandPass;
            }
            if (ft - f64::from(FILTER_ID_NOTCH)).abs() < FILTER_FAMILY_ID_TOL {
                return Self::Notch;
            }
            if (ft - f64::from(FILTER_ID_HP)).abs() < FILTER_FAMILY_ID_TOL
                || (ft - f64::from(FILTER_ID_SALLEN_KEY_HP)).abs() < FILTER_FAMILY_ID_TOL
            {
                return Self::HighPass;
            }
        }
        Self::Unspecified
    }
}

#[must_use]
fn resolve_ladder_24_topology(
    family: FilterResponseFamily,
    lower: &str,
    is_zdf: bool,
    is_hp: bool,
) -> (&'static str, f32) {
    if lower == "lp24" {
        return ("LadderFilter", FILTER_ID_LP);
    }
    match family {
        FilterResponseFamily::BandPass => ("LadderFilter", FILTER_ID_BP),
        FilterResponseFamily::Notch => ("LadderFilter", FILTER_ID_NOTCH),
        FilterResponseFamily::HighPass if lower == "ladder" => ("LadderFilter", FILTER_ID_HP),
        FilterResponseFamily::LowPass => ("LadderFilter", FILTER_ID_LP),
        FilterResponseFamily::Unspecified | FilterResponseFamily::HighPass => {
            if is_zdf {
                ("ZdfFilter", FILTER_ID_ZDF_LADDER24_OR_LP18)
            } else if is_hp && lower == "ladder" {
                ("LadderFilter", FILTER_ID_HP)
            } else {
                ("LadderFilter", FILTER_ID_LP)
            }
        }
    }
}

/// Resolves a filter topology tag (`#svf`, `#ladder`, `#diode`, `#sallen_key`, ...) while preserving
/// the stage's [`FilterResponseFamily`] (`lpf`, `hpf`, `bpf`, `notch`).
#[must_use]
pub fn resolve_filter_topology_with_family(
    base_canonical_module: &str,
    family: FilterResponseFamily,
    symbol: &str,
) -> Option<(&'static str, f32)> {
    let lower = symbol.trim().trim_start_matches('#').to_ascii_lowercase();
    let is_hp = family == FilterResponseFamily::HighPass || base_canonical_module == "HighPass";
    let is_zdf = base_canonical_module == "ZdfFilter";
    let is_ladder = base_canonical_module == "LadderFilter";
    match lower.as_str() {
        "ladder" | "ladder24" | "ladder_24" | "ladder_4p" | "lp24" => {
            Some(resolve_ladder_24_topology(family, &lower, is_zdf, is_hp))
        }
        "ladder12" | "ladder_12" | "ladder_2p" | "lp12" => {
            if is_zdf && family == FilterResponseFamily::Unspecified && lower != "lp12" {
                Some(("ZdfFilter", FILTER_ID_LADDER12))
            } else {
                Some(("LadderFilter", FILTER_ID_LADDER12))
            }
        }
        "ladder18" | "ladder_18" | "ladder_3p" | "lp18" => {
            Some(("LadderFilter", FILTER_ID_ZDF_LADDER24_OR_LP18))
        }
        "hp24" | "ladder_hp" => Some(("LadderFilter", FILTER_ID_HP)),
        "bp24" | "ladder_bp" => Some(("LadderFilter", FILTER_ID_BP)),
        "diode" | "diode_ladder" | "diode_lp" | "acid" => Some(("ZdfFilter", FILTER_ID_DIODE_LP)),
        "sallen_key" | "sallen_key_lp" => {
            if is_hp && lower == "sallen_key" {
                Some(("ZdfFilter", FILTER_ID_SALLEN_KEY_HP))
            } else {
                Some(("ZdfFilter", FILTER_ID_SALLEN_KEY_LP))
            }
        }
        "sallen_key_hp" => Some(("ZdfFilter", FILTER_ID_SALLEN_KEY_HP)),
        "svf" => match family {
            FilterResponseFamily::BandPass => Some(("ZdfFilter", FILTER_ID_BP)),
            FilterResponseFamily::Notch => Some(("ZdfFilter", FILTER_ID_NOTCH)),
            FilterResponseFamily::HighPass => Some(("ZdfFilter", FILTER_ID_HP)),
            FilterResponseFamily::LowPass | FilterResponseFamily::Unspecified => {
                if is_hp {
                    Some(("ZdfFilter", FILTER_ID_HP))
                } else {
                    Some(("ZdfFilter", FILTER_ID_LP))
                }
            }
        },
        "svf_lp" => Some(("ZdfFilter", FILTER_ID_LP)),
        "lp" | "lpf" | "lowpass" | "low_pass" => {
            if is_ladder {
                Some(("LadderFilter", FILTER_ID_LP))
            } else {
                Some(("ZdfFilter", FILTER_ID_LP))
            }
        }
        "svf_hp" | "hp" | "hpf" | "highpass" | "high_pass" => {
            if is_ladder && lower != "svf_hp" {
                Some(("LadderFilter", FILTER_ID_HP))
            } else {
                Some(("ZdfFilter", FILTER_ID_HP))
            }
        }
        "svf_bp" | "bp" | "bpf" | "bandpass" | "band_pass" => {
            if is_ladder && lower != "svf_bp" {
                Some(("LadderFilter", FILTER_ID_BP))
            } else {
                Some(("ZdfFilter", FILTER_ID_BP))
            }
        }
        "svf_notch" | "notch" | "band_reject" | "brf" => {
            if is_ladder && lower != "svf_notch" {
                Some(("LadderFilter", FILTER_ID_NOTCH))
            } else {
                Some(("ZdfFilter", FILTER_ID_NOTCH))
            }
        }
        "svf_morph" | "morph" => Some(("ZdfFilter", FILTER_ID_SVF_MORPH)),
        _ => None,
    }
}

/// Inspects `params` for a symbolic filter topology override (`type:` / `mode:` / `filter_type:`)
/// and resolves `(target_canonical_module, filter_type_id)` while preserving the stage's response family.
#[must_use]
pub fn resolve_node_filter_topology(
    canonical_module: &str,
    params: &HashMap<String, serde_json::Value>,
    node_id_hint: Option<&str>,
) -> Option<(&'static str, f32)> {
    if !super::instrument_params::is_filter_topology_module(canonical_module) {
        return None;
    }
    let raw_type = params
        .get(PARAM_TYPE)
        .and_then(serde_json::Value::as_str)
        .or_else(|| params.get(PARAM_MODE).and_then(serde_json::Value::as_str))
        .or_else(|| {
            params
                .get(PARAM_FILTER_TYPE)
                .and_then(serde_json::Value::as_str)
        })?;
    let existing_ft = params
        .get(PARAM_FILTER_TYPE)
        .and_then(serde_json::Value::as_f64);
    let family =
        FilterResponseFamily::from_module_and_params(canonical_module, existing_ft, node_id_hint);
    resolve_filter_topology_with_family(canonical_module, family, raw_type)
}
