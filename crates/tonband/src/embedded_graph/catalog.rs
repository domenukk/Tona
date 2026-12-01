//! Strongly-typed `ModuleRegistry` catalog DTOs and port/parameter resolution helpers.

use alloc::{borrow::Cow, boxed::Box, format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    constants::{
        DEFAULT_EMBEDDED_SAMPLE_RATE_HZ, MAX_EMBEDDED_SAMPLE_RATE_HZ, MIN_EMBEDDED_SAMPLE_RATE_HZ,
        NODE_UUID_NAMESPACE_HI, PARAM_ATTACK, PARAM_BYPASS, PARAM_CUTOFF, PARAM_DAMPING,
        PARAM_DECAY, PARAM_DEPTH, PARAM_DETUNE, PARAM_DRIVE, PARAM_FEEDBACK, PARAM_GAIN, PARAM_MIX,
        PARAM_PAN, PARAM_PITCH, PARAM_RATE, PARAM_RELEASE, PARAM_RESONANCE, PARAM_ROOM,
        PARAM_SUSTAIN, PARAM_WAVEFORM, PORT_AUDIO_IN, PORT_AUDIO_OUT, PORT_IN, PORT_IN_AUDIO,
        PORT_IN_SIGNAL, PORT_INPUT, PORT_OUT, PORT_OUT_AUDIO, PORT_OUTPUT,
    },
    error::EmbeddedGraphError,
};
use crate::{
    graph::{DataType, GraphNode, NodeDefinition, NodeId, PortDefinition, PortType},
    modules::{
        ModuleRegistry,
        names::{MODULE_AMPLIFIER, MODULE_MASTER_BUS},
        registry::{ModuleDescriptor, eq_ident_normalized},
    },
};

static SHARED_EMBEDDED_REGISTRY: spin::Once<ModuleRegistry> = spin::Once::new();

/// Returns a shared, lazily initialized [`ModuleRegistry`] without repeated heap construction.
#[must_use]
pub fn global_embedded_registry() -> &'static ModuleRegistry {
    SHARED_EMBEDDED_REGISTRY.call_once(ModuleRegistry::default)
}

/// Summary metadata for a single registered `tonband` DSP module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbeddedModuleSummary {
    /// Canonical `PascalCase` module identifier (such as `"PolySynth"` or `"ZdfFilter"`).
    pub name: String,
    /// Canonical `snake_case` module identifier (such as `"poly_synth"` or `"zdf_filter"`).
    pub snake_name: String,
    /// Functional category (`"synth"`, `"filter"`, `"effect"`, `"dynamics"`, `"modulator"`, etc.).
    pub category: String,
    /// Accepted shorthand aliases (including `snake_case`).
    pub aliases: Vec<String>,
    /// Concise module description.
    pub description: String,
    /// `true` when the module generates audio/MIDI without requiring an upstream audio input.
    pub is_generator: bool,
}

/// Port metadata for an input or output pin on an [`EmbeddedModuleDescriptor`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbeddedPortDescriptor {
    /// Canonical port name.
    pub name: String,
    /// Accepted signal data types (`"audio"`, `"midi"`, `"control"`, etc.).
    pub data_types: Vec<String>,
    /// `true` when the port is marked mandatory.
    pub required: bool,
    /// Port documentation string.
    pub documentation: String,
}

/// Parameter metadata for a controllable parameter on an [`EmbeddedModuleDescriptor`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmbeddedParameterDescriptor {
    /// Canonical parameter name passed to `set_node_parameter` / `resolve_param_index`.
    pub name: String,
    /// Human-readable display label.
    pub label: String,
    /// Minimum numeric value.
    pub min: f32,
    /// Maximum numeric value.
    pub max: f32,
    /// Default numeric value.
    pub default: f32,
    /// Physical unit suffix (such as `"Hz"`, `"dB"`, `"ms"`, or `""`).
    pub unit: String,
    /// `true` when values are quantized to integers or enum indices.
    pub is_integer: bool,
    /// Discrete enum variant labels when the parameter is an enum.
    pub enum_labels: Option<Vec<String>>,
    /// Parameter documentation string.
    pub doc: String,
}

/// Full strongly-typed schema for a single `tonband` module, including ports and parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmbeddedModuleDescriptor {
    /// Canonical `PascalCase` module identifier.
    pub name: String,
    /// Canonical `snake_case` module identifier.
    pub snake_name: String,
    /// Functional category.
    pub category: String,
    /// Accepted shorthand aliases.
    pub aliases: Vec<String>,
    /// Priority-ordered primary macro parameter names.
    pub macro_parameters: Vec<String>,
    /// Concise module description.
    pub description: String,
    /// `true` when the module is a generator/source.
    pub is_generator: bool,
    /// Declared input ports.
    pub inputs: Vec<EmbeddedPortDescriptor>,
    /// Declared output ports.
    pub outputs: Vec<EmbeddedPortDescriptor>,
    /// Declared controllable parameters.
    pub parameters: Vec<EmbeddedParameterDescriptor>,
}

fn map_port_descriptor(port: &PortDefinition) -> EmbeddedPortDescriptor {
    EmbeddedPortDescriptor {
        name: port.name.clone(),
        data_types: port
            .data_types
            .iter()
            .map(|dt| format!("{dt:?}").to_ascii_lowercase())
            .collect(),
        required: matches!(port.required, PortType::Mandatory),
        documentation: port.documentation.clone(),
    }
}

fn summary_from_descriptor(
    registry: &ModuleRegistry,
    desc: &ModuleDescriptor,
) -> EmbeddedModuleSummary {
    EmbeddedModuleSummary {
        name: String::from(desc.name),
        snake_name: desc.snake_case_name(),
        category: String::from(desc.category),
        aliases: desc.effective_aliases(),
        description: String::from(desc.description),
        is_generator: registry.is_generator(desc.name),
    }
}

/// Returns strongly-typed summaries for all modules registered in [`ModuleRegistry`].
#[must_use]
pub fn list_available_modules() -> Vec<EmbeddedModuleSummary> {
    let registry = global_embedded_registry();
    registry
        .get_registered_modules()
        .iter()
        .map(|desc| summary_from_descriptor(registry, desc))
        .collect()
}

/// Looks up the full strongly-typed [`EmbeddedModuleDescriptor`] for `module_type` (or any alias),
/// returning `None` if `module_type` is empty or unrecognized.
#[must_use]
pub fn find_module_descriptor(module_type: &str) -> Option<EmbeddedModuleDescriptor> {
    let clean = module_type.trim();
    if clean.is_empty() {
        return None;
    }
    let registry = global_embedded_registry();
    let canonical = registry.resolve_canonical_name(clean).or_else(|| {
        eq_ident_normalized(clean, MODULE_MASTER_BUS)
            .then(|| registry.resolve_canonical_name(MODULE_AMPLIFIER))
            .flatten()
    })?;
    let desc = registry
        .get_registered_modules()
        .iter()
        .find(|m| m.name == canonical)?;
    let prototype = (desc.factory)();
    let def = prototype.definition();
    let params = prototype.parameters();
    Some(EmbeddedModuleDescriptor {
        name: String::from(desc.name),
        snake_name: desc.snake_case_name(),
        category: String::from(desc.category),
        aliases: desc.effective_aliases(),
        macro_parameters: desc
            .macro_parameters
            .iter()
            .map(|&s| String::from(s))
            .collect(),
        description: String::from(desc.description),
        is_generator: registry.is_generator(desc.name) || prototype.is_generator(),
        inputs: def.inputs.iter().map(map_port_descriptor).collect(),
        outputs: def.outputs.iter().map(map_port_descriptor).collect(),
        parameters: params
            .into_iter()
            .map(|p| EmbeddedParameterDescriptor {
                name: p.name,
                label: p.label,
                min: p.min,
                max: p.max,
                default: p.default,
                unit: p.unit,
                is_integer: p.is_integer,
                enum_labels: p.enum_labels,
                doc: p.doc,
            })
            .collect(),
    })
}

/// Returns the full strongly-typed [`EmbeddedModuleDescriptor`] for `module_type` (or any alias).
///
/// # Errors
///
/// Returns an error string if `module_type` is empty or does not match a registered module.
pub fn module_descriptor(module_type: &str) -> Result<EmbeddedModuleDescriptor, String> {
    let clean = module_type.trim();
    if clean.is_empty() {
        return Err(String::from("Module type must not be empty"));
    }
    find_module_descriptor(clean).ok_or_else(|| format!("Unknown tonband module '{clean}'"))
}

/// Serializes [`list_available_modules`] as a JSON array of [`EmbeddedModuleSummary`] objects.
///
/// # Errors
///
/// Returns an error string if JSON serialization fails.
pub fn list_available_modules_json() -> Result<String, String> {
    let summaries = list_available_modules();
    serde_json::to_string(&summaries)
        .map_err(|err| format!("Failed to serialize module summaries: {err}"))
}

/// Serializes [`module_descriptor`] for `module_type` as a JSON [`EmbeddedModuleDescriptor`] object.
///
/// # Errors
///
/// Returns an error string if `module_type` is unknown or if JSON serialization fails.
pub fn module_descriptor_json(module_type: &str) -> Result<String, String> {
    let descriptor = module_descriptor(module_type)?;
    serde_json::to_string(&descriptor)
        .map_err(|err| format!("Failed to serialize module descriptor: {err}"))
}

#[must_use]
pub(crate) const fn node_uuid_from_u32(node_id: u32) -> NodeId {
    NodeId(Uuid::from_u64_pair(NODE_UUID_NAMESPACE_HI, node_id as u64))
}

#[must_use]
pub(crate) const fn sanitize_sample_rate_hz(sample_rate: f32) -> f32 {
    if sample_rate.is_finite() {
        sample_rate.clamp(MIN_EMBEDDED_SAMPLE_RATE_HZ, MAX_EMBEDDED_SAMPLE_RATE_HZ)
    } else {
        DEFAULT_EMBEDDED_SAMPLE_RATE_HZ
    }
}

pub(crate) fn instantiate_module_node_typed(
    node_id: u32,
    module_type: &str,
) -> Result<(String, Box<dyn GraphNode>), EmbeddedGraphError> {
    let clean = module_type.trim();
    if clean.is_empty() {
        return Err(EmbeddedGraphError::EmptyModuleType { node_id });
    }
    let registry = global_embedded_registry();
    if let Some(canonical) = registry.resolve_canonical_name(clean)
        && let Some(node) = registry.create_node(canonical)
    {
        return Ok((String::from(canonical), node));
    }
    if eq_ident_normalized(clean, MODULE_MASTER_BUS)
        && let Some(node) = registry.create_node(MODULE_AMPLIFIER)
    {
        return Ok((String::from(MODULE_AMPLIFIER), node));
    }
    Err(EmbeddedGraphError::UnknownModule {
        node_id,
        module_type: String::from(clean),
    })
}

pub(crate) fn instantiate_module_node(
    module_type: &str,
) -> Result<(String, Box<dyn GraphNode>), String> {
    instantiate_module_node_typed(0, module_type).map_err(|err| match err {
        EmbeddedGraphError::EmptyModuleType { .. } => String::from("Module type must not be empty"),
        EmbeddedGraphError::UnknownModule { module_type, .. } => {
            format!("Unknown tonband module '{module_type}'")
        }
        other => format!("{other}"),
    })
}

#[must_use]
pub(crate) fn find_matching_port<'a>(
    ports: &'a [PortDefinition],
    candidate: &str,
) -> Option<&'a str> {
    ports
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(candidate) || eq_ident_normalized(&p.name, candidate))
        .map(|p| p.name.as_str())
}

pub(crate) fn resolve_output_port_typed(
    node_id: u32,
    def: &NodeDefinition,
    requested_port: &str,
) -> Result<String, EmbeddedGraphError> {
    let clean = requested_port.trim();
    if def.outputs.is_empty() {
        return Err(EmbeddedGraphError::InvalidPort {
            node_id,
            port: String::from(clean),
            message: format!("Node {node_id} ('{}') exposes no output ports", def.name),
        });
    }
    if !clean.is_empty()
        && let Some(matched) = find_matching_port(&def.outputs, clean)
    {
        return Ok(String::from(matched));
    }
    if clean.is_empty()
        || clean.eq_ignore_ascii_case(PORT_OUT)
        || clean.eq_ignore_ascii_case(PORT_OUTPUT)
        || clean.eq_ignore_ascii_case(PORT_AUDIO_OUT)
        || clean.eq_ignore_ascii_case(PORT_OUT_AUDIO)
    {
        let fallback = def
            .outputs
            .iter()
            .find(|p| p.data_types.contains(&DataType::Audio))
            .or_else(|| def.outputs.first());
        if let Some(port) = fallback {
            return Ok(port.name.clone());
        }
    }
    Err(EmbeddedGraphError::InvalidPort {
        node_id,
        port: String::from(clean),
        message: format!(
            "Unknown output port '{clean}' on node {node_id} ('{}')",
            def.name
        ),
    })
}

pub(crate) fn resolve_output_port_name(
    node_id: u32,
    def: &NodeDefinition,
    requested_port: &str,
) -> Result<String, String> {
    resolve_output_port_typed(node_id, def, requested_port).map_err(|err| format!("{err}"))
}

pub(crate) fn resolve_input_port_typed(
    node_id: u32,
    canonical_module: &str,
    def: &NodeDefinition,
    requested_port: &str,
) -> Result<String, EmbeddedGraphError> {
    let clean = requested_port.trim();
    if def.inputs.is_empty() {
        return Err(EmbeddedGraphError::InvalidPort {
            node_id,
            port: String::from(clean),
            message: format!("Node {node_id} ('{}') exposes no input ports", def.name),
        });
    }
    if !clean.is_empty() {
        if let Some(matched) = find_matching_port(&def.inputs, clean) {
            return Ok(String::from(matched));
        }
        let aliased = global_embedded_registry().resolve_parameter_name(canonical_module, clean);
        if let Some(matched) = find_matching_port(&def.inputs, &aliased) {
            return Ok(String::from(matched));
        }
    }
    if clean.is_empty()
        || clean.eq_ignore_ascii_case(PORT_IN)
        || clean.eq_ignore_ascii_case(PORT_INPUT)
        || clean.eq_ignore_ascii_case(PORT_AUDIO_IN)
        || clean.eq_ignore_ascii_case(PORT_IN_SIGNAL)
        || clean.eq_ignore_ascii_case(PORT_IN_AUDIO)
    {
        let fallback = def
            .inputs
            .iter()
            .find(|p| p.data_types.contains(&DataType::Audio))
            .or_else(|| def.inputs.first());
        if let Some(port) = fallback {
            return Ok(port.name.clone());
        }
    }
    Err(EmbeddedGraphError::InvalidPort {
        node_id,
        port: String::from(clean),
        message: format!(
            "Unknown input port '{clean}' on node {node_id} ('{}')",
            def.name
        ),
    })
}

pub(crate) fn resolve_input_port_name(
    node_id: u32,
    canonical_module: &str,
    def: &NodeDefinition,
    requested_port: &str,
) -> Result<String, String> {
    resolve_input_port_typed(node_id, canonical_module, def, requested_port)
        .map_err(|err| format!("{err}"))
}

#[must_use]
pub(crate) fn static_param_cow(param_name: &str) -> Cow<'static, str> {
    match param_name {
        PARAM_BYPASS => Cow::Borrowed(PARAM_BYPASS),
        PARAM_CUTOFF => Cow::Borrowed(PARAM_CUTOFF),
        PARAM_RESONANCE => Cow::Borrowed(PARAM_RESONANCE),
        PARAM_GAIN => Cow::Borrowed(PARAM_GAIN),
        PARAM_DRIVE => Cow::Borrowed(PARAM_DRIVE),
        PARAM_MIX => Cow::Borrowed(PARAM_MIX),
        PARAM_DECAY => Cow::Borrowed(PARAM_DECAY),
        PARAM_DAMPING => Cow::Borrowed(PARAM_DAMPING),
        PARAM_ATTACK => Cow::Borrowed(PARAM_ATTACK),
        PARAM_SUSTAIN => Cow::Borrowed(PARAM_SUSTAIN),
        PARAM_RELEASE => Cow::Borrowed(PARAM_RELEASE),
        PARAM_PAN => Cow::Borrowed(PARAM_PAN),
        PARAM_WAVEFORM => Cow::Borrowed(PARAM_WAVEFORM),
        PARAM_DETUNE => Cow::Borrowed(PARAM_DETUNE),
        PARAM_RATE => Cow::Borrowed(PARAM_RATE),
        PARAM_DEPTH => Cow::Borrowed(PARAM_DEPTH),
        PARAM_FEEDBACK => Cow::Borrowed(PARAM_FEEDBACK),
        PARAM_ROOM => Cow::Borrowed(PARAM_ROOM),
        PARAM_PITCH => Cow::Borrowed(PARAM_PITCH),
        other => Cow::Owned(String::from(other)),
    }
}

#[must_use]
pub(crate) const fn common_shorthand_param_fallback(raw: &str) -> &'static str {
    if raw.eq_ignore_ascii_case("res") || raw.eq_ignore_ascii_case("q") {
        PARAM_RESONANCE
    } else if raw.eq_ignore_ascii_case("freq") || raw.eq_ignore_ascii_case("frequency") {
        PARAM_CUTOFF
    } else if raw.eq_ignore_ascii_case("vol")
        || raw.eq_ignore_ascii_case("volume")
        || raw.eq_ignore_ascii_case("level")
    {
        PARAM_GAIN
    } else {
        ""
    }
}

pub(crate) fn build_initial_fast_params(
    node: &dyn GraphNode,
    def: &NodeDefinition,
) -> (Vec<Cow<'static, str>>, Vec<f32>, Vec<bool>) {
    let declared = node.parameters();
    let cap = declared.len() + def.inputs.len() + 1;
    let mut names: Vec<Cow<'static, str>> = Vec::with_capacity(cap);
    let mut values: Vec<f32> = Vec::with_capacity(cap);
    for p in declared {
        if !names.iter().any(|existing| existing.as_ref() == p.name) {
            names.push(static_param_cow(&p.name));
            values.push(p.default);
        }
    }
    for port in &def.inputs {
        if !names.iter().any(|existing| existing.as_ref() == port.name) {
            let init_val = node
                .get_parameter(&port.name)
                .and_then(|dv| dv.as_control())
                .unwrap_or(0.0);
            names.push(static_param_cow(&port.name));
            values.push(init_val);
        }
    }
    if !names
        .iter()
        .any(|existing| existing.as_ref() == PARAM_BYPASS)
    {
        names.push(Cow::Borrowed(PARAM_BYPASS));
        values.push(0.0);
    }
    let set_flags = alloc::vec![false; names.len()];
    (names, values, set_flags)
}
