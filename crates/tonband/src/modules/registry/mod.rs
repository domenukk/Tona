//! Dynamic, feature-aware module registry for the audio engine.
//!
//! Allows registering, unregistering, querying, and instantiating modular DSP nodes
//! dynamically, without hardcoding monolithic static module tables.

use alloc::{
    boxed::Box,
    string::{String, ToString},
    vec::Vec,
};
use core::fmt;

#[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
use crate::modules::names::MODULE_CLAP;
// Feature-gated name constants: imported only when their descriptor is compiled,
// so the import is genuinely used in every feature combination (no blanket allow needed).
#[cfg(feature = "convolution-ir")]
use crate::modules::names::MODULE_CONVOLUTION;
#[cfg(feature = "fundsp-drums")]
use crate::modules::names::MODULE_DRUM_MACHINE;
#[cfg(feature = "super-nodes")]
use crate::modules::names::MODULE_MASTER_BUS;
#[cfg(feature = "super-nodes")]
use crate::modules::names::MODULE_SAMPLER;
#[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
use crate::modules::names::MODULE_VST3;
#[cfg(feature = "spatial-3d")]
use crate::modules::names::{MODULE_AMBISONICS_ENCODE, MODULE_ATMOS, MODULE_SPATIAL_3D};
#[cfg(feature = "all_modules")]
use crate::modules::names::{
    MODULE_AUDIO_IN, MODULE_COMPING, MODULE_DJ_FILTER, MODULE_DJ_MIXER, MODULE_DJ_REMIX_DECK,
    MODULE_DJ_STEMS, MODULE_DJ_STEMS_AUTO, MODULE_EXPRESSION_MAP, MODULE_GROOVE, MODULE_MIDI_CC,
    MODULE_PITCH_LOCK, MODULE_SAMPLING_RECORDER, MODULE_TIMELINE, MODULE_TUNING, MODULE_VISUALIZER,
    MODULE_VOCODER, MODULE_WFS,
};
#[cfg(feature = "synth-fx")]
use crate::modules::names::{
    MODULE_DE_ESSER, MODULE_MODAL_SYNTH, MODULE_NITRO, MODULE_PITCH_SHIFTER, MODULE_PUNCH,
    MODULE_SPRING_REVERB,
};
use crate::{
    graph::{GraphNode, LeadingArgument, NodeDefinition, ParameterDefinition},
    modules::names::{
        MODULE_ADDITIVE, MODULE_AMPLIFIER, MODULE_ARPEGGIATOR, MODULE_ARRANGER, MODULE_AUDIO_CLIP,
        MODULE_AUTO_PAN, MODULE_BITCRUSHER, MODULE_CHORD_RESONATOR, MODULE_CHORDIFIER,
        MODULE_CHORUS, MODULE_CLAP_SYNTH, MODULE_CLIP_LAUNCHER, MODULE_CODEC_LOSS, MODULE_COMB,
        MODULE_COMPRESSOR, MODULE_CUE_MIX, MODULE_CV_GATE, MODULE_DELAY, MODULE_DISTORTION,
        MODULE_DJ_DECK, MODULE_DJ_EQ, MODULE_DJ_ERA_MATCH, MODULE_DJ_FREEZE, MODULE_DJ_FX,
        MODULE_DJ_TIMECODE, MODULE_DYNAMIC_EQ, MODULE_ENVELOPE, MODULE_ENVELOPE_FOLLOWER,
        MODULE_EQ, MODULE_EUCLIDEAN, MODULE_EXCITER, MODULE_FILTER_SELECTION, MODULE_FLANGER,
        MODULE_FM, MODULE_FORMANT, MODULE_FREQUENCY_SHIFTER, MODULE_GRAIN_DELAY, MODULE_GRANULAR,
        MODULE_HIGH_PASS, MODULE_HIHAT_SYNTH, MODULE_HOWLER, MODULE_KICK_SYNTH,
        MODULE_LADDER_FILTER, MODULE_LFO, MODULE_LIMITER, MODULE_LINEAR_PHASE_EQ,
        MODULE_LIVE_LOOPER, MODULE_LOFI_DECK, MODULE_LOOPER, MODULE_LOW_PASS, MODULE_MID_SIDE,
        MODULE_MOD_MAP, MODULE_MONO_MAKER, MODULE_MULT, MODULE_MULTIBAND_COMP,
        MODULE_MULTIBAND_COMPRESSOR, MODULE_MULTIBAND_TRANSIENT, MODULE_MULTITAP_DELAY,
        MODULE_NEURAL_AMP, MODULE_NOISE, MODULE_NOISE_GATE, MODULE_OSCILLATOR, MODULE_OVERDRIVE,
        MODULE_PHASE_DISTORTION, MODULE_PHASER, MODULE_PING_PONG_DELAY, MODULE_POLY_SYNTH,
        MODULE_RANDOM, MODULE_RESONATOR, MODULE_REVERB, MODULE_RING_MODULATOR, MODULE_SNARE_SYNTH,
        MODULE_SOFT_CLIPPER, MODULE_SPECTRAL_BALANCER, MODULE_SPECTRAL_DEMASK, MODULE_SPRING,
        MODULE_STEREO_IMAGER, MODULE_SUBHARMONIC, MODULE_SYNTH, MODULE_TONALANG, MODULE_TRACK_BUS,
        MODULE_TREMOLO, MODULE_TURING_MACHINE, MODULE_UPWARD_COMPRESSOR, MODULE_VECTOR_SYNTH,
        MODULE_WARP, MODULE_WAVEGUIDE, MODULE_WAVETABLE, MODULE_ZDF_FILTER,
    },
};

#[cfg(feature = "module-docs")]
macro_rules! module_doc {
    ($file:literal) => {
        include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/docs/modules/", $file))
    };
}

#[cfg(not(feature = "module-docs"))]
macro_rules! module_doc {
    ($file:literal) => {
        ""
    };
}

/// Compares two identifiers case-insensitively while ignoring `_` and `-` separators.
///
/// This allows canonical `PascalCase` module names (e.g. `MonoMaker`, `LadderFilter`,
/// `PingPongDelay`, `MultibandCompressor`) to match `snake_case` (`mono_maker`,
/// `ladder_filter`, `ping_pong_delay`), `kebab-case` (`mono-maker`), and `flatcase`
/// (`monomaker`, `ladderfilter`) automatically without manual alias tables.
#[must_use]
pub fn eq_ident_normalized(a: &str, b: &str) -> bool {
    let is_sep = |c: u8| c == b'_' || c == b'-' || c == b' ';
    let iter_a = a
        .bytes()
        .filter(|&c| !is_sep(c))
        .map(|c| c.to_ascii_lowercase());
    let iter_b = b
        .bytes()
        .filter(|&c| !is_sep(c))
        .map(|c| c.to_ascii_lowercase());
    iter_a.eq(iter_b)
}

/// Metadata and instantiation factory for a registered modular audio node.
#[derive(Clone, Copy)]
pub struct ModuleDescriptor {
    /// Canonical module identifier (e.g. `PolySynth`, `LadderFilter`).
    pub name: &'static str,
    /// High-level category (e.g. "synth", "filter", "effect", "dynamics", "utility").
    pub category: &'static str,
    /// Registered semantic aliases for user-facing shorthand and scripting.
    ///
    /// Note: `snake_case`, `kebab-case`, and `flatcase` spellings of [`Self::name`]
    /// are resolved automatically by [`ModuleRegistry::resolve_canonical_name`] and
    /// must not be duplicated here.
    pub aliases: &'static [&'static str],
    /// Module-specific parameter aliases mapping musical shorthand names to internal port names.
    pub parameter_aliases: &'static [(&'static str, &'static str)],
    /// Primary macro controls exposed to touch/hardware device strips in order of priority.
    pub macro_parameters: &'static [&'static str],
    /// Human-readable documentation description.
    pub description: &'static str,
    /// Factory function to instantiate a default `GraphNode`.
    pub factory: fn() -> Box<dyn GraphNode>,
}

impl ModuleDescriptor {
    /// Returns the canonical `snake_case` spelling of [`Self::name`] (e.g. `"mono_maker"` for `"MonoMaker"`).
    #[must_use]
    pub fn snake_case_name(&self) -> String {
        crate::modules::plugin_host_common::to_snake_case(self.name)
    }

    /// Returns the auto-generated `snake_case` spelling of [`Self::name`] followed by all
    /// distinct semantic [`Self::aliases`].
    #[must_use]
    pub fn effective_aliases(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(self.aliases.len() + 1);
        let snake = self.snake_case_name();
        if !snake.is_empty() && snake != self.name {
            out.push(snake);
        }
        for &alias in self.aliases {
            if !out.iter().any(|existing| existing == alias) {
                out.push(alias.to_string());
            }
        }
        out
    }
}

impl fmt::Debug for ModuleDescriptor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ModuleDescriptor")
            .field("name", &self.name)
            .field("category", &self.category)
            .field("aliases", &self.aliases)
            .field("parameter_aliases", &self.parameter_aliases)
            .field("macro_parameters", &self.macro_parameters)
            .field("description", &self.description)
            .finish_non_exhaustive()
    }
}

/// Cached static metadata derived once from a module's prototype `GraphNode` instance so
/// repeated compiler/evaluator queries (`get_node_definition`, `get_valid_parameters`,
/// `get_positional_parameters`) never re-allocate DSP buffers on the heap.
#[derive(Debug, Clone)]
struct CachedModuleMetadata {
    definition: NodeDefinition,
    leading_argument: LeadingArgument,
    parameter_definitions: Vec<ParameterDefinition>,
    valid_parameters: Vec<String>,
    positional_parameters: Vec<String>,
}

impl CachedModuleMetadata {
    fn from_descriptor(descriptor: &ModuleDescriptor) -> Self {
        let node = (descriptor.factory)();
        let definition = node.definition();
        let params = node.parameters();

        let mut valid_parameters: Vec<String> =
            definition.inputs.iter().map(|p| p.name.clone()).collect();
        for param in &params {
            if !valid_parameters
                .iter()
                .any(|existing| eq_ident_normalized(existing, &param.name))
            {
                valid_parameters.push(param.name.clone());
            }
        }
        for &(_, target) in descriptor.parameter_aliases {
            if node.get_parameter(target).is_some()
                && !valid_parameters
                    .iter()
                    .any(|existing| eq_ident_normalized(existing, target))
            {
                valid_parameters.push(target.to_string());
            }
        }

        let mut positional_parameters: Vec<String> = definition
            .inputs
            .iter()
            .filter(|p| {
                p.data_types.contains(&crate::graph::DataType::Control)
                    && !p.required.is_mandatory()
            })
            .map(|p| p.name.clone())
            .collect();
        for parameter in &params {
            if !positional_parameters.contains(&parameter.name) {
                positional_parameters.push(parameter.name.clone());
            }
        }

        Self {
            leading_argument: node.leading_argument(),
            definition,
            parameter_definitions: params,
            valid_parameters,
            positional_parameters,
        }
    }
}

/// Dynamic registry of modular DSP nodes.
#[derive(Debug)]
pub struct ModuleRegistry {
    modules: Vec<ModuleDescriptor>,
    name_index: spin::Once<name_index::ModuleNameIndex>,
    metadata_cache: Vec<spin::Once<CachedModuleMetadata>>,
}

impl ModuleRegistry {
    /// Creates an empty module registry.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modules: Vec::new(),
            name_index: spin::Once::new(),
            metadata_cache: Vec::new(),
        }
    }

    /// Creates a `ModuleRegistry` populated from an iterator of [`ModuleDescriptor`]s.
    #[must_use]
    pub fn from_descriptors<I: IntoIterator<Item = ModuleDescriptor>>(descriptors: I) -> Self {
        let mut reg = Self::new();
        for descriptor in descriptors {
            reg.register(descriptor);
        }
        reg
    }

    /// Returns a cloned snapshot of all registered [`ModuleDescriptor`] entries.
    #[must_use]
    pub fn clone_descriptors(&self) -> Vec<ModuleDescriptor> {
        self.modules.clone()
    }

    /// Registers a new modular audio node descriptor.
    pub fn register(&mut self, descriptor: ModuleDescriptor) {
        self.name_index = spin::Once::new();
        if let Some(pos) = self.modules.iter().position(|m| m.name == descriptor.name) {
            self.modules[pos] = descriptor;
            self.metadata_cache[pos] = spin::Once::new();
        } else {
            self.modules.push(descriptor);
            self.metadata_cache.push(spin::Once::new());
        }
    }

    /// Unregisters an audio node by canonical name (or normalized `snake_case` / `flatcase` spelling).
    pub fn unregister(&mut self, name: &str) -> bool {
        let clean = name.trim();
        if let Some(pos) = self
            .modules
            .iter()
            .position(|m| eq_ident_normalized(m.name, clean))
        {
            self.name_index = spin::Once::new();
            self.modules.remove(pos);
            self.metadata_cache.remove(pos);
            true
        } else {
            false
        }
    }

    /// Returns whether a module name or alias is registered.
    #[must_use]
    pub fn is_registered(&self, name_or_alias: &str) -> bool {
        self.resolve_canonical_name(name_or_alias).is_some()
    }

    /// Resolves a canonical name (`PascalCase`, `snake_case`, `kebab-case`, `flatcase`) or
    /// registered semantic alias to its canonical registered name in `O(1)` time.
    #[must_use]
    pub fn resolve_canonical_name(&self, name_or_alias: &str) -> Option<&'static str> {
        let clean = name_or_alias.trim();
        if clean.is_empty() {
            return None;
        }
        self.name_index
            .call_once(|| name_index::ModuleNameIndex::build(&self.modules))
            .resolve(clean)
            .map(|(name, _)| name)
    }

    /// Instantiates a new boxed `GraphNode` instance for the given module name or alias.
    #[must_use]
    pub fn create_node(&self, name_or_alias: &str) -> Option<Box<dyn GraphNode>> {
        let idx = self.resolve_module_index(name_or_alias)?;
        Some((self.modules[idx].factory)())
    }

    /// Instantiates a boxed `GraphNode` for the given module name or alias, passing an optional
    /// external `plugin_path` when instantiating `SandboxedVst3Node` (`MODULE_VST3`) or `ClapNode` (`MODULE_CLAP`).
    #[must_use]
    pub fn create_plugin_node(
        &self,
        name_or_alias: &str,
        plugin_path: Option<&str>,
    ) -> Option<Box<dyn GraphNode>> {
        let canonical = self.resolve_canonical_name(name_or_alias)?;
        if let Some(path) = plugin_path
            && !path.trim().is_empty()
        {
            #[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
            if canonical == MODULE_VST3 {
                return Some(Box::new(crate::modules::vst3::SandboxedVst3Node::new(
                    path.to_string(),
                )));
            }
            #[cfg(all(feature = "std", feature = "all_modules", not(target_arch = "wasm32")))]
            if canonical == MODULE_CLAP {
                return Some(Box::new(crate::modules::clap_host::ClapNode::new(path)));
            }
        }
        self.create_node(canonical)
    }

    /// Resolves `name_or_alias` to its index in `self.modules` in `O(1)` time.
    fn resolve_module_index(&self, name_or_alias: &str) -> Option<usize> {
        let clean = name_or_alias.trim();
        if clean.is_empty() {
            return None;
        }
        self.name_index
            .call_once(|| name_index::ModuleNameIndex::build(&self.modules))
            .resolve(clean)
            .map(|(_, idx)| idx)
    }

    fn cached_metadata(&self, name_or_alias: &str) -> Option<&CachedModuleMetadata> {
        let idx = self.resolve_module_index(name_or_alias)?;
        let descriptor = &self.modules[idx];
        Some(
            self.metadata_cache[idx]
                .call_once(|| CachedModuleMetadata::from_descriptor(descriptor)),
        )
    }

    /// Returns the `NodeDefinition` for a registered module.
    #[must_use]
    pub fn get_node_definition(&self, name_or_alias: &str) -> Option<NodeDefinition> {
        Some(self.cached_metadata(name_or_alias)?.definition.clone())
    }

    /// Returns all valid parameter and input port names derived dynamically from the node.
    #[must_use]
    pub fn get_valid_parameters(&self, name_or_alias: &str) -> Vec<String> {
        self.cached_metadata(name_or_alias)
            .map_or_else(Vec::new, |meta| meta.valid_parameters.clone())
    }

    /// What a module constructor's leading positional argument means (SPEC §8.2); positional
    /// parameters bind after it.
    #[must_use]
    pub fn get_leading_argument(&self, name_or_alias: &str) -> LeadingArgument {
        self.cached_metadata(name_or_alias)
            .map_or(LeadingArgument::None, |meta| meta.leading_argument)
    }

    /// Returns the declared definition (range, default, unit) of `param_name` on a module,
    /// resolving the module's parameter aliases first.
    #[must_use]
    pub fn get_parameter_definition(
        &self,
        name_or_alias: &str,
        param_name: &str,
    ) -> Option<ParameterDefinition> {
        let resolved = self.resolve_parameter_name(name_or_alias, param_name);
        self.cached_metadata(name_or_alias)?
            .parameter_definitions
            .iter()
            .find(|definition| definition.name == resolved)
            .cloned()
    }

    /// Returns the declared [`crate::graph::ParamUnit`] of `param_name` on a module without
    /// cloning [`ParameterDefinition`] strings or enum tag vectors on hot control paths.
    #[must_use]
    pub fn get_parameter_unit_kind(
        &self,
        name_or_alias: &str,
        param_name: &str,
    ) -> Option<crate::graph::ParamUnit> {
        let resolved = self.resolve_parameter_name(name_or_alias, param_name);
        self.cached_metadata(name_or_alias)?
            .parameter_definitions
            .iter()
            .find(|definition| definition.name == resolved)
            .map(ParameterDefinition::unit_kind)
    }

    /// Returns the module's declared parameter order, which positional arguments bind to
    /// (`Tona` SPEC §8.2): optional control input ports in declaration order (required
    /// ports such as `in_signal` are the signal path, not parameters), followed by the node's
    /// remaining `#[parameter]` fields in declaration order.
    #[must_use]
    pub fn get_positional_parameters(&self, name_or_alias: &str) -> Vec<String> {
        self.cached_metadata(name_or_alias)
            .map_or_else(Vec::new, |meta| meta.positional_parameters.clone())
    }

    /// Returns the positional binding order for a call spelled `callee(...)` (SPEC §8.2).
    ///
    /// A call spelled like one of the module's own parameters (or parameter aliases) binds its
    /// first positional argument to that parameter (`pan(-0.3)` on `Amplifier` sets `pan`, not
    /// `gain`); every other call uses [`Self::get_positional_parameters`] unchanged.
    #[must_use]
    pub fn get_call_positional_parameters(&self, name_or_alias: &str, callee: &str) -> Vec<String> {
        let mut order = self.get_positional_parameters(name_or_alias);
        let resolved_callee = self.resolve_parameter_name(name_or_alias, callee);
        if let Some(called_index) = order.iter().position(|parameter| {
            eq_ident_normalized(parameter, callee)
                || eq_ident_normalized(parameter, &resolved_callee)
        }) {
            let called_parameter = order.remove(called_index);
            order.insert(0, called_parameter);
        }
        order
    }

    /// Returns the primary macro parameters declared for this module in priority order.
    #[must_use]
    pub fn get_macro_parameters(&self, name_or_alias: &str) -> &'static [&'static str] {
        self.resolve_module_index(name_or_alias)
            .map_or(&[], |idx| self.modules[idx].macro_parameters)
    }

    /// Returns the parameter aliases registered specifically for this module.
    #[must_use]
    pub fn get_parameter_aliases(
        &self,
        name_or_alias: &str,
    ) -> &'static [(&'static str, &'static str)] {
        self.resolve_module_index(name_or_alias)
            .map_or(&[], |idx| self.modules[idx].parameter_aliases)
    }

    /// Resolves a parameter name using the module's declared parameter aliases.
    #[must_use]
    pub fn resolve_parameter_name(&self, module_name: &str, param_name: &str) -> String {
        let clean = param_name.trim();
        for &(alias, target) in self.get_parameter_aliases(module_name) {
            if alias.eq_ignore_ascii_case(clean) {
                return target.to_string();
            }
        }
        clean.to_string()
    }

    /// Returns all registered module descriptors.
    #[must_use]
    pub fn get_registered_modules(&self) -> &[ModuleDescriptor] {
        &self.modules
    }

    /// Returns a list of all canonical module names registered in this instance.
    #[must_use]
    pub fn get_registered_names(&self) -> Vec<&'static str> {
        self.modules.iter().map(|m| m.name).collect()
    }

    /// Returns the category string for a registered module in `O(1)` time.
    #[must_use]
    pub fn get_category(&self, name_or_alias: &str) -> Option<&'static str> {
        let idx = self.resolve_module_index(name_or_alias)?;
        Some(self.modules[idx].category)
    }

    /// Returns true if the module is a sound generator (synth, drum, sampler, etc.).
    #[must_use]
    pub fn is_generator(&self, name_or_alias: &str) -> bool {
        matches!(
            self.get_category(name_or_alias),
            Some("synth" | "drums" | "drum" | "sampler" | "generator" | "instrument")
        )
    }

    /// Returns true if the module is a control, modulator, sequencer, or metering-sink module
    /// whose output should NOT be automatically wired to the audio master bus.
    #[must_use]
    pub fn is_control_or_utility(&self, name_or_alias: &str) -> bool {
        let Some(canonical) = self.resolve_canonical_name(name_or_alias) else {
            return false;
        };
        if matches!(
            canonical,
            MODULE_AMPLIFIER
                | MODULE_STEREO_IMAGER
                | MODULE_MONO_MAKER
                | MODULE_TRACK_BUS
                | MODULE_MULT
                | MODULE_MID_SIDE
        ) {
            return false;
        }
        matches!(
            self.get_category(canonical),
            Some("modulator" | "utility" | "sequencer")
        )
    }
}

impl Default for ModuleRegistry {
    fn default() -> Self {
        let mut reg = Self::new();

        // 1. Synthesizers & Sound Generators
        Self::register_instruments(&mut reg);

        reg.register(ModuleDescriptor {
            name: MODULE_TONALANG,
            category: "synth",
            aliases: &["vs_sub", "sub_script", "inception"],
            parameter_aliases: &[
                ("depth", "recursion"),
                ("preset", "program"),
                ("x", "macro_x"),
                ("y", "macro_y"),
                ("speed", "time_scale"),
                ("vol", "gain"),
            ],
            macro_parameters: &[
                "program",
                "recursion",
                "macro_x",
                "macro_y",
                "time_scale",
                "mix",
            ],
            description: module_doc!("tonalang.md"),
            factory: || Box::new(crate::modules::tonalang::TonalangNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_SYNTH,
            category: "synth",
            aliases: &["analogmono", "basssynth", "subbass", "sub"],
            parameter_aliases: &[
                ("wave", "osc1_waveform"),
                ("osc", "osc1_waveform"),
                ("waveform", "osc1_waveform"),
                ("freq", "cutoff"),
                ("res", "resonance"),
                ("vol", "gain"),
                ("volume", "gain"),
                ("level", "gain"),
                ("osc1_type", "osc1_waveform"),
                ("osc2_type", "osc2_waveform"),
                ("osc3_type", "osc3_waveform"),
            ],
            macro_parameters: &[],
            description: module_doc!("synth.md"),
            factory: || Box::new(crate::modules::synth::SynthNode::new(16)),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_FM,
            category: "synth",
            aliases: &["fm_synth"],
            parameter_aliases: &[
                ("carrier", "op1_ratio"),
                ("carrier_ratio", "op1_ratio"),
                ("tone", "cutoff"),
                ("ratio", "op2_ratio"),
                ("mod_ratio", "op2_ratio"),
                ("index", "fm_depth"),
                ("mod_index", "fm_depth"),
                ("depth", "fm_depth"),
            ],
            macro_parameters: &[],
            description: module_doc!("fm.md"),
            factory: || Box::new(crate::modules::fm::FmSynthNode::new(16)),
        });

        #[cfg(feature = "super-nodes")]
        reg.register(ModuleDescriptor {
            name: MODULE_SAMPLER,
            category: "synth",
            aliases: &["sample", "multisample", "soundfont", "sfz", "rompler"],
            parameter_aliases: &[
                ("sample", "sample"),
                ("file", "sample"),
                ("path", "sample"),
                ("pitch_shift", "pitch"),
                ("freq", "cutoff"),
                ("loop_mode", "loop"),
                ("loop", "loop"),
                ("gain", "volume"),
                ("vol", "volume"),
                ("level", "volume"),
            ],
            macro_parameters: &[],
            description: module_doc!("sampler.md"),
            factory: || Box::new(crate::modules::sampler::SamplerNode::new(16)),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_NOISE,
            category: "synth",
            aliases: &["noise_generator", "whitenoise", "pinknoise"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: module_doc!("noise.md"),
            factory: || Box::new(crate::modules::noise::NoiseNode::default()),
        });

        // 2. Filters & Equalizers
        reg.register(ModuleDescriptor {
            name: MODULE_LADDER_FILTER,
            category: "filter",
            aliases: &["filter", "ladder", "ladder24"],
            parameter_aliases: &[
                ("freq", "cutoff"),
                ("frequency", "cutoff"),
                ("filter_cutoff", "cutoff"),
                ("resonance", "res"),
                ("filter_res", "res"),
                ("filter_resonance", "res"),
                ("mode", "filter_type"),
                ("type", "filter_type"),
            ],
            macro_parameters: &["cutoff", "resonance"],
            description: module_doc!("ladder_filter.md"),
            factory: || Box::new(crate::modules::ladder_filter::LadderFilterNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_HIGH_PASS,
            category: "filter",
            aliases: &["hpf", "lowcut", "hipass"],
            parameter_aliases: &[
                ("freq", "cutoff"),
                ("frequency", "cutoff"),
                ("q", "resonance"),
                ("res", "resonance"),
            ],
            macro_parameters: &["cutoff", "resonance"],
            description: "Zero-delay feedback (TPT SVF) High-Pass filter with 12/24 dB/oct slope.",
            factory: || Box::new(crate::modules::high_pass::HighPassNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_LOW_PASS,
            category: "filter",
            aliases: &["lpf", "highcut", "lopass"],
            parameter_aliases: &[
                ("freq", "cutoff"),
                ("frequency", "cutoff"),
                ("q", "resonance"),
                ("res", "resonance"),
            ],
            macro_parameters: &[],
            description: "Zero-delay feedback (TPT SVF) Low-Pass filter with 12/24 dB/oct slope.",
            factory: || Box::new(crate::modules::high_pass::LowPassNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_EXCITER,
            category: "filter",
            aliases: &["aural_exciter", "air_exciter", "harmonic_exciter"],
            parameter_aliases: &[
                ("cutoff", "freq"),
                ("frequency", "freq"),
                ("harmonics", "drive"),
                ("amount", "drive"),
                ("wet", "mix"),
            ],
            macro_parameters: &[],
            description: "High-frequency harmonic exciter with ZDF SVF crossover and DC blocker.",
            factory: || Box::new(crate::modules::exciter::ExciterNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_EQ,
            category: "filter",
            aliases: &["equalizer", "eq3", "parametric_eq"],
            parameter_aliases: &[
                ("low", "low_gain"),
                ("low_shelf", "low_freq"),
                ("low_cutoff", "low_freq"),
                ("mid", "peak1_gain"),
                ("mid_gain", "peak1_gain"),
                ("mid_freq", "peak1_freq"),
                ("mid_q", "peak1_q"),
                ("mid_shape", "peak1_shape"),
                ("high", "high_gain"),
                ("high_shelf", "high_freq"),
                ("high_cutoff", "high_freq"),
            ],
            macro_parameters: &[],
            description: module_doc!("eq.md"),
            factory: || Box::new(crate::modules::eq::EqNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_COMB,
            category: "filter",
            aliases: &["comb_filter"],
            parameter_aliases: &[
                ("frequency", "freq"),
                ("cutoff", "freq"),
                ("tune", "freq"),
                ("fb", "feedback"),
                ("resonance", "feedback"),
            ],
            macro_parameters: &[],
            description: module_doc!("comb.md"),
            factory: || Box::new(crate::modules::comb::CombNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_FORMANT,
            category: "filter",
            aliases: &["formant_filter", "vowel", "vowel_filter"],
            parameter_aliases: &[
                ("v", "vowel"),
                ("vow", "vowel"),
                ("res", "resonance"),
                ("emphasis", "resonance"),
                ("mix", "resonance"),
                ("wet", "resonance"),
            ],
            macro_parameters: &[],
            description: module_doc!("formant.md"),
            factory: || Box::new(crate::modules::formant::FormantNode::default()),
        });

        // 3. Time-Based & Spatial Effects
        reg.register(ModuleDescriptor {
            name: MODULE_DELAY,
            category: "effect",
            aliases: &["echo", "stereodelay", "echodelay", "analogdelay"],
            parameter_aliases: &[
                ("delay", "time"),
                ("sync", "time"),
                ("damp", "damping"),
                ("ping_pong", "ping_pong"),
                ("pingpong", "ping_pong"),
            ],
            macro_parameters: &[],
            description: module_doc!("delay.md"),
            factory: || Box::new(crate::modules::delay::DelayNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_PING_PONG_DELAY,
            category: "effect",
            aliases: &["ping_pong"],
            parameter_aliases: &[("delay", "time"), ("sync", "time"), ("damp", "damping")],
            macro_parameters: &[],
            description: module_doc!("ping_pong_delay.md"),
            factory: || Box::new(crate::modules::ping_pong_delay::PingPongDelayNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_REVERB,
            category: "effect",
            aliases: &[
                "verb",
                "space",
                "studioreverb",
                "hall",
                "room",
                "reverbspace",
                "cavernreverb",
            ],
            parameter_aliases: &[
                ("room", "decay"),
                ("room_size", "decay"),
                ("damp", "damping"),
                ("predelay", "pre_delay"),
                ("decay_time", "rt60"),
                ("early", "er_level"),
                ("early_reflections", "er_level"),
            ],
            macro_parameters: &["room", "mix", "damping", "pre_delay", "width"],
            description: module_doc!("reverb.md"),
            factory: || Box::new(crate::modules::reverb::ReverbNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_CHORUS,
            category: "effect",
            aliases: &["ensemble", "dimension"],
            parameter_aliases: &[
                ("type", "mode"),
                ("bbd_warmth", "warmth"),
                ("tone", "warmth"),
            ],
            macro_parameters: &[],
            description: module_doc!("chorus.md"),
            factory: || Box::new(crate::modules::chorus::ChorusNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_FLANGER,
            category: "effect",
            aliases: &["flange"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: module_doc!("flanger.md"),
            factory: || Box::new(crate::modules::flanger::FlangerNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_PHASER,
            category: "effect",
            aliases: &["phase"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: module_doc!("phaser.md"),
            factory: || Box::new(crate::modules::phaser::PhaserNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_TREMOLO,
            category: "effect",
            aliases: &["trem"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: module_doc!("tremolo.md"),
            factory: || Box::new(crate::modules::tremolo::TremoloNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_AUTO_PAN,
            category: "effect",
            aliases: &["panner"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: module_doc!("auto_pan.md"),
            factory: || Box::new(crate::modules::auto_pan::AutoPanNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_RING_MODULATOR,
            category: "effect",
            aliases: &["ring_mod"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: module_doc!("ring_modulator.md"),
            factory: || Box::new(crate::modules::ring_modulator::RingModulatorNode::default()),
        });

        // 4. Dynamics & Distortion
        reg.register(ModuleDescriptor {
            name: MODULE_DISTORTION,
            category: "distortion",
            aliases: &["dist", "distort", "drive", "fuzz", "tubescream"],
            parameter_aliases: &[("sat", "drive"), ("type", "mode")],
            macro_parameters: &[],
            description: module_doc!("distortion.md"),
            factory: || Box::new(crate::modules::distortion::DistortionNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_COMPRESSOR,
            category: "dynamics",
            aliases: &[
                "comp",
                "compress",
                "sidechain_comp",
                "ducking",
                "ducker",
                "duck",
                "buscomp",
            ],
            parameter_aliases: &[
                ("threshold", "thresh"),
                ("gain", "makeup"),
                ("vol", "makeup"),
                ("volume", "makeup"),
                ("ducking", "ratio"),
                ("det_mode", "detection_mode"),
                ("rms_win", "rms_window_ms"),
                ("sc_hpf", "sidechain_hpf"),
                ("hpf", "sidechain_hpf"),
            ],
            macro_parameters: &[],
            description: module_doc!("compressor.md"),
            factory: || Box::new(crate::modules::compressor::CompressorNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_LIMITER,
            category: "dynamics",
            aliases: &["limit", "brickwall", "maximizer"],
            parameter_aliases: &[
                ("thresh", "ceiling"),
                ("threshold", "ceiling"),
                ("gain", "makeup"),
                ("vol", "makeup"),
                ("volume", "makeup"),
            ],
            macro_parameters: &[],
            description: module_doc!("limiter.md"),
            factory: || Box::new(crate::modules::limiter::LimiterNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_BITCRUSHER,
            category: "dynamics",
            aliases: &["crush", "bitcrush", "decimator"],
            parameter_aliases: &[("crush", "bits")],
            macro_parameters: &[],
            description: module_doc!("bitcrusher.md"),
            factory: || Box::new(crate::modules::bitcrusher::BitcrusherNode::default()),
        });

        // 5. Modulators & Routing Utilities
        reg.register(ModuleDescriptor {
            name: MODULE_LFO,
            category: "modulator",
            aliases: &["modulator"],
            parameter_aliases: &[("freq", "rate"), ("frequency", "rate")],
            macro_parameters: &[],
            description: module_doc!("lfo.md"),
            factory: || Box::new(crate::modules::lfo::LfoNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_ENVELOPE,
            category: "modulator",
            aliases: &["env", "adsr"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: module_doc!("envelope.md"),
            factory: || Box::new(crate::modules::envelope::EnvelopeNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_MOD_MAP,
            category: "modulator",
            aliases: &[],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: module_doc!("mod_map.md"),
            factory: || Box::new(crate::modules::mod_map::ModMapNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_AMPLIFIER,
            category: "utility",
            #[cfg(feature = "synth-fx")]
            aliases: &["amp", "gain", "pan"],
            #[cfg(not(feature = "synth-fx"))]
            aliases: &["amp", "gain", "pan", "bus", "group"],
            parameter_aliases: &[("vol", "gain"), ("volume", "gain"), ("level", "gain")],
            macro_parameters: &[],
            description: module_doc!("amplifier.md"),
            factory: || Box::new(crate::modules::amplifier::AmplifierNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_STEREO_IMAGER,
            category: "utility",
            aliases: &["stereo", "imager", "width", "widen"],
            parameter_aliases: &[("stereo", "width"), ("imager", "width")],
            macro_parameters: &[],
            description: module_doc!("stereo_imager.md"),
            factory: || Box::new(crate::modules::stereo_imager::StereoImagerNode::default()),
        });

        reg.register(ModuleDescriptor {
            name: MODULE_EUCLIDEAN,
            category: "sequencer",
            aliases: &["euclid"],
            parameter_aliases: &[],
            macro_parameters: &[],
            description: module_doc!("euclidean.md"),
            factory: || Box::new(crate::modules::euclidean::EuclideanSequencerNode::default()),
        });

        Self::register_extended(&mut reg);
        Self::register_sinks(&mut reg);
        reg
    }
}

pub(crate) mod extended;
pub(crate) mod feature_gated;
pub(crate) mod instruments;
mod name_index;
pub(crate) mod sinks;
