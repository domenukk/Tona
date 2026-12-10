//! Registry-driven `wasm32`-safe deserialization for `NodeData`, `TonaRackState`, and `ProjectState`.
//!
//! Uses `serde_json::value::RawValue` envelopes and `ModuleRegistry` dispatch so preset,
//! project, and undo payloads deserialize deterministically without relying on `typetag`/`inventory`
//! static constructors on `wasm32-unknown-unknown` shared-memory builds.

use std::collections::HashMap;
#[cfg(target_arch = "wasm32")]
use std::collections::HashSet;

use bevy::math::Vec2;
use fast_rands::StdRand;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::value::RawValue;
use uuid::Uuid;

use crate::core::{
    module::ModuleRegistry,
    state::{
        MacroDef, NodeData, NodeGroupDef, NodeMetadata, NodeState, ProjectState, TonaRackState,
        ViewData, WireData, XYPadDef,
    },
};

/// Maximum number of DSP graph nodes accepted when importing a patch JSON (`4,096`).
pub const MAX_PATCH_NODES: usize = 4_096;

/// Maximum number of DSP graph wires accepted when importing a patch JSON (`16,384`).
pub const MAX_PATCH_WIRES: usize = 16_384;

/// Maximum 0-based index accepted on dynamically indexed port groups (`in0..`, `out0..`, `midi_out_0..`).
const MAX_DYNAMIC_PORT_INDEX: u32 = 256;

/// Minimal typed envelope extracting only the `"type"` discriminator tag from a JSON object.
#[derive(Debug, Deserialize)]
struct NodeTypeEnvelope {
    #[serde(rename = "type")]
    type_name: String,
}

/// Strongly-typed wire envelope for `NodeData` backed by `RawValue` for its polymorphic `state`.
#[derive(Debug, Deserialize)]
struct RawNodeData {
    state: Box<RawValue>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    position: Vec2,
    #[cfg(feature = "std")]
    #[serde(default)]
    metadata: NodeMetadata,
    #[serde(default)]
    group_id: Option<Uuid>,
}

/// Strongly-typed wire envelope for `TonaRackState` backed by `RawValue` entries.
#[derive(Debug, Deserialize)]
struct RawTonaRackState {
    globals: HashMap<String, Box<RawValue>>,
    nodes: HashMap<Uuid, RawNodeData>,
    wires: Vec<WireData>,
    #[serde(default)]
    view: ViewData,
    #[serde(default)]
    xy_pads: Vec<XYPadDef>,
    #[serde(default)]
    macros: HashMap<String, MacroDef>,
    #[serde(default)]
    groups: HashMap<Uuid, NodeGroupDef>,
}

/// Strongly-typed wire envelope for `ProjectState`.
#[derive(Debug, Deserialize)]
struct RawProjectState {
    name: String,
    version: String,
    data: RawTonaRackState,
}

/// Deserializes a concrete `NodeState` struct `S` from a JSON object string.
///
/// # Errors
/// Returns an error message when `raw_json` is not valid JSON for `S` or lacks a non-empty `"type"` tag.
pub fn deserialize_typed_node_state<S>(
    module_name: &str,
    raw_json: &str,
) -> Result<Box<dyn NodeState>, String>
where
    S: NodeState + DeserializeOwned + 'static,
{
    let envelope = parse_type_envelope(raw_json)
        .map_err(|err| format!("Invalid {module_name} state envelope: {err}"))?;
    if envelope.type_name.trim().is_empty() {
        return Err(format!(
            "Failed to deserialize {module_name} state: empty 'type' discriminator"
        ));
    }
    serde_json::from_str::<S>(raw_json)
        .map(|state| Box::new(state) as Box<dyn NodeState>)
        .map_err(|err| format!("Failed to deserialize {module_name} state: {err}"))
}

/// Deserializes either a wrapper `NodeState` struct `W` or a flat engine struct `E` mapped into `W`.
///
/// Validates the `"type"` discriminator tag up front so malformed objects cannot silently default.
///
/// # Errors
/// Returns an error if the `"type"` discriminator is missing/empty or neither `W` nor `E` parses.
pub fn deserialize_wrapped_or_engine_node_state<W, E, F>(
    module_name: &str,
    raw_json: &str,
    wrap_engine: F,
) -> Result<Box<dyn NodeState>, String>
where
    W: NodeState + DeserializeOwned + 'static,
    E: DeserializeOwned,
    F: FnOnce(E) -> W,
{
    let envelope = parse_type_envelope(raw_json)
        .map_err(|err| format!("Invalid {module_name} state envelope: {err}"))?;
    if envelope.type_name.trim().is_empty() {
        return Err(format!(
            "Failed to deserialize {module_name} state: empty 'type' discriminator"
        ));
    }
    match serde_json::from_str::<W>(raw_json) {
        Ok(state) => Ok(Box::new(state)),
        Err(wrapper_err) => serde_json::from_str::<E>(raw_json)
            .map(|engine_state| Box::new(wrap_engine(engine_state)) as Box<dyn NodeState>)
            .map_err(|engine_err| {
                format!(
                    "Failed to deserialize {module_name} state (wrapper: {wrapper_err}; engine: {engine_err})"
                )
            }),
    }
}

/// Validates a JSON object envelope for a stateless unit `NodeState` and returns `default_state`.
///
/// Unit structs (`struct FooState;`) serialize via `typetag` as `{"type": "Foo"}` maps rather than
/// `null`, so direct `serde_json::from_str::<FooState>` would reject the map. Validating the
/// `NodeTypeEnvelope` confirms well-formed JSON with a non-empty `"type"` tag before returning the
/// module's stateless instance.
///
/// # Errors
/// Returns an error if `raw_json` is not a JSON object containing a non-empty `"type"` string.
pub fn deserialize_unit_node_state(
    raw_json: &str,
    default_state: Box<dyn NodeState>,
) -> Result<Box<dyn NodeState>, String> {
    let envelope = parse_type_envelope(raw_json)?;
    if envelope.type_name.trim().is_empty() {
        return Err("Unit node state envelope has an empty 'type' discriminator".to_string());
    }
    Ok(default_state)
}

fn parse_type_envelope(raw_json: &str) -> Result<NodeTypeEnvelope, String> {
    serde_json::from_str::<NodeTypeEnvelope>(raw_json)
        .map_err(|err| format!("Failed to parse node state 'type' tag: {err}"))
}

fn deserialize_builtin_global(
    tag: &str,
    raw_json: &str,
) -> Option<Result<Box<dyn NodeState>, String>> {
    match tag {
        "GlobalSettings" => Some(deserialize_typed_node_state::<
            crate::core::data_model::GlobalSettings,
        >("GlobalSettings", raw_json)),
        "SynthState" => Some(deserialize_typed_node_state::<
            crate::core::data_model::SynthState,
        >("SynthState", raw_json)),
        "Arranger" => Some(deserialize_typed_node_state::<
            audio_engine::data_model::arranger::ArrangerState,
        >("Arranger", raw_json)),
        "Universal Sequencer" | "SequencerState" => Some(deserialize_typed_node_state::<
            crate::core::data_model::SequencerState,
        >("Universal Sequencer", raw_json)),
        #[cfg(feature = "all_nodes")]
        "Timeline" => Some(deserialize_typed_node_state::<
            audio_engine::modules::timeline::TimelineState,
        >("Timeline", raw_json)),
        _ => None,
    }
}

fn deserialize_global_entry(
    key: &str,
    raw: &RawValue,
    registry: &ModuleRegistry,
) -> Result<Box<dyn NodeState>, String> {
    let raw_json = raw.get();
    let envelope = parse_type_envelope(raw_json)
        .map_err(|err| format!("Invalid global '{key}' envelope: {err}"))?;
    if let Some(res) = deserialize_builtin_global(envelope.type_name.as_str(), raw_json) {
        return res;
    }
    if registry.get(&envelope.type_name).is_some() {
        return registry.deserialize_state_json(&envelope.type_name, raw_json);
    }
    if let Some(res) = deserialize_builtin_global(key, raw_json) {
        return res;
    }
    registry.deserialize_state_json(&envelope.type_name, raw_json)
}

#[cfg(target_arch = "wasm32")]
fn is_wasm_native_only_plugin_host(type_name: &str) -> bool {
    matches!(
        type_name,
        "AudioUnit" | "CLAP Host" | "SandboxedVst3" | "WasmDsp" | "WasmDspModuleState"
    )
}

fn build_node_data(
    raw_node: RawNodeData,
    type_name: &str,
    registry: &ModuleRegistry,
) -> Result<NodeData, String> {
    let state = registry.deserialize_state_json(type_name, raw_node.state.get())?;
    Ok(NodeData {
        state,
        name: raw_node.name,
        position: raw_node.position,
        #[cfg(feature = "std")]
        metadata: raw_node.metadata,
        #[cfg(not(feature = "std"))]
        metadata: NodeMetadata::new(),
        group_id: raw_node.group_id,
    })
}

/// Deserializes a single `NodeData` JSON payload using `registry`.
///
/// # Errors
/// Returns an error if the JSON syntax is invalid, the `"type"` discriminator is missing or
/// unregistered, or the module state payload fails typed deserialization.
pub fn node_data_from_json_with_registry(
    json: &str,
    registry: &ModuleRegistry,
) -> Result<NodeData, String> {
    let raw_node = serde_json::from_str::<RawNodeData>(json)
        .map_err(|err| format!("Failed to parse NodeData envelope: {err}"))?;
    let envelope = parse_type_envelope(raw_node.state.get())?;
    build_node_data(raw_node, &envelope.type_name, registry)
}

fn validate_view_finiteness(view: &ViewData) -> Result<(), String> {
    if !view.translation.is_finite() {
        return Err(format!(
            "Patch view.translation contains non-finite coordinates: {:?}",
            view.translation
        ));
    }
    if !view.scale.is_finite() || view.scale.x <= 0.0 || view.scale.y <= 0.0 || view.scale.z <= 0.0
    {
        return Err(format!(
            "Patch view.scale must be finite and strictly positive, got {:?}",
            view.scale
        ));
    }
    Ok(())
}

fn port_group_with_bounded_index(name: &str) -> Option<(&str, u32)> {
    let idx = name.rfind('_')?;
    let prefix = &name[..idx];
    let suffix = &name[idx + 1..];
    if prefix.is_empty() || suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let parsed = match suffix.parse::<u32>() {
        Ok(n) if n < MAX_DYNAMIC_PORT_INDEX => n,
        Ok(_) => return None,
        Err(err) => {
            bevy::log::trace!("Dynamic port index overflow on '{name}': {err}");
            return None;
        }
    };
    let canonical_group = if prefix == "midi_drums" || prefix == "midi_synth" {
        "midi_out"
    } else {
        prefix
    };
    Some((canonical_group, parsed))
}

fn alpha_prefix_with_bounded_index(name: &str) -> Option<(&str, u32)> {
    let digit_start = name.find(|c: char| c.is_ascii_digit())?;
    let prefix = &name[..digit_start];
    let suffix = &name[digit_start..];
    if prefix.is_empty()
        || !prefix.bytes().all(|b| b.is_ascii_alphabetic())
        || suffix.is_empty()
        || !suffix.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    match suffix.parse::<u32>() {
        Ok(n) if n < MAX_DYNAMIC_PORT_INDEX => Some((prefix, n)),
        Ok(_) => None,
        Err(err) => {
            bevy::log::trace!("Dynamic port prefix index overflow on '{name}': {err}");
            None
        }
    }
}

/// Checks whether `port_name` matches a declared port or bounded dynamic port group.
#[must_use]
pub fn is_known_port_on_definition(
    port_name: &str,
    ports: &[audio_engine::graph::PortDefinition],
) -> bool {
    if port_name.trim().is_empty() {
        return false;
    }
    if ports.iter().any(|p| p.name == port_name) {
        return true;
    }
    if (port_name == "in" && ports.iter().any(|p| p.name == "input"))
        || (port_name == "input" && ports.iter().any(|p| p.name == "in"))
    {
        return true;
    }
    if let Some((req_group, _)) = port_group_with_bounded_index(port_name)
        && ports
            .iter()
            .any(|p| port_group_with_bounded_index(&p.name).is_some_and(|(g, _)| g == req_group))
    {
        return true;
    }
    if let Some((req_pfx, _)) = alpha_prefix_with_bounded_index(port_name)
        && ports.iter().any(|p| {
            alpha_prefix_with_bounded_index(&p.name).is_some_and(|(pfx, _)| pfx == req_pfx)
        })
    {
        return true;
    }
    false
}

/// Validates patch node/wire caps, finite coordinates, non-dangling wires, no self-loops, and port names.
///
/// # Errors
/// Returns a descriptive error string on the first structural or numeric invariant violation.
pub fn validate_patch_graph_integrity(
    state: &TonaRackState,
    registry: &ModuleRegistry,
) -> Result<(), String> {
    if state.nodes.len() > MAX_PATCH_NODES {
        return Err(format!(
            "Patch node count ({}) exceeds maximum allowed ({MAX_PATCH_NODES}).",
            state.nodes.len()
        ));
    }
    if state.wires.len() > MAX_PATCH_WIRES {
        return Err(format!(
            "Patch wire count ({}) exceeds maximum allowed ({MAX_PATCH_WIRES}).",
            state.wires.len()
        ));
    }
    validate_view_finiteness(&state.view)?;

    let mut defs = HashMap::with_capacity(state.nodes.len());
    for (id, node) in &state.nodes {
        let name = node.state.module_name();
        if !node.position.is_finite() {
            return Err(format!(
                "Node '{name}' (ID: {id:?}) has non-finite position {:?}.",
                node.position
            ));
        }
        let module = registry
            .get(name)
            .ok_or_else(|| format!("Node '{name}' (ID: {id:?}) uses an unknown module type."))?;
        let def = module.spawn_audio_node_with_state(Some(node)).definition();
        defs.insert(*id, def);
    }

    for wire in &state.wires {
        let src_def = defs.get(&wire.source_node).ok_or_else(|| {
            format!(
                "Wire references dangling source_node {:?} (port '{}').",
                wire.source_node, wire.source_port
            )
        })?;
        let dst_def = defs.get(&wire.dest_node).ok_or_else(|| {
            format!(
                "Wire references dangling dest_node {:?} (port '{}').",
                wire.dest_node, wire.dest_port
            )
        })?;
        if !is_known_port_on_definition(&wire.source_port, &src_def.outputs) {
            return Err(format!(
                "Wire from node {:?} references unknown output port '{}'.",
                wire.source_node, wire.source_port
            ));
        }
        if !is_known_port_on_definition(&wire.dest_port, &dst_def.inputs) {
            return Err(format!(
                "Wire to node {:?} references unknown input port '{}'.",
                wire.dest_node, wire.dest_port
            ));
        }
        if wire.source_node == wire.dest_node {
            let src_types = src_def
                .outputs
                .iter()
                .find(|p| p.name == wire.source_port)
                .map_or(&[][..], |p| p.data_types.as_slice());
            let dst_types = dst_def
                .inputs
                .iter()
                .find(|p| p.name == wire.dest_port)
                .map_or(&[][..], |p| p.data_types.as_slice());
            if let Err(reason) =
                crate::ui::interaction::connection_rules::validate_directed_port_types(
                    crate::audio::graph::NodeId(wire.source_node),
                    &wire.source_port,
                    src_types,
                    crate::audio::graph::NodeId(wire.dest_node),
                    &wire.dest_port,
                    dst_types,
                )
            {
                return Err(format!(
                    "Wire on node {:?} ('{}' -> '{}') is illegal: {}.",
                    wire.source_node,
                    wire.source_port,
                    wire.dest_port,
                    reason.ui_message()
                ));
            }
        }
    }
    Ok(())
}

fn tonarack_state_from_raw(
    raw_state: RawTonaRackState,
    registry: &ModuleRegistry,
) -> Result<TonaRackState, String> {
    if raw_state.nodes.len() > MAX_PATCH_NODES {
        return Err(format!(
            "Patch node count ({}) exceeds maximum allowed ({MAX_PATCH_NODES})",
            raw_state.nodes.len()
        ));
    }
    if raw_state.wires.len() > MAX_PATCH_WIRES {
        return Err(format!(
            "Patch wire count ({}) exceeds maximum allowed ({MAX_PATCH_WIRES})",
            raw_state.wires.len()
        ));
    }
    validate_view_finiteness(&raw_state.view)?;

    let mut globals = HashMap::with_capacity(raw_state.globals.len());
    for (key, raw_global) in raw_state.globals {
        let state = deserialize_global_entry(&key, &raw_global, registry)?;
        globals.insert(key, state);
    }

    let mut nodes = HashMap::with_capacity(raw_state.nodes.len());
    #[cfg(target_arch = "wasm32")]
    let mut skipped_nodes = HashSet::new();

    for (uuid, raw_node) in raw_state.nodes {
        if !raw_node.position.is_finite() {
            return Err(format!(
                "Node {uuid} has non-finite position {:?}",
                raw_node.position
            ));
        }
        let envelope = parse_type_envelope(raw_node.state.get())
            .map_err(|err| format!("Invalid state envelope on node {uuid}: {err}"))?;
        #[cfg(target_arch = "wasm32")]
        if registry.get(&envelope.type_name).is_none()
            && is_wasm_native_only_plugin_host(&envelope.type_name)
        {
            bevy::log::warn!(
                "Skipping native-only plugin host node {uuid} ('{}') on wasm32",
                envelope.type_name
            );
            skipped_nodes.insert(uuid);
            continue;
        }
        let node_data = build_node_data(raw_node, &envelope.type_name, registry)
            .map_err(|err| format!("Node {uuid} ('{}'): {err}", envelope.type_name))?;
        nodes.insert(uuid, node_data);
    }

    #[cfg(target_arch = "wasm32")]
    let wires = raw_state
        .wires
        .into_iter()
        .filter(|wire| {
            !skipped_nodes.contains(&wire.source_node) && !skipped_nodes.contains(&wire.dest_node)
        })
        .collect();
    #[cfg(not(target_arch = "wasm32"))]
    let wires = raw_state.wires;

    Ok(TonaRackState {
        globals,
        rng: StdRand::new(),
        nodes,
        wires,
        view: raw_state.view,
        xy_pads: raw_state.xy_pads,
        macros: raw_state.macros,
        groups: raw_state.groups,
    })
}

/// Deserializes a `TonaRackState` JSON payload using `registry`.
///
/// # Errors
/// Returns an error if the JSON syntax is invalid or any global/node state fails deserialization.
pub fn tonarack_state_from_json_with_registry(
    json: &str,
    registry: &ModuleRegistry,
) -> Result<TonaRackState, String> {
    let raw_state = serde_json::from_str::<RawTonaRackState>(json)
        .map_err(|err| format!("Failed to parse TonaRackState envelope: {err}"))?;
    tonarack_state_from_raw(raw_state, registry)
}

/// Deserializes a `ProjectState` JSON payload using `registry`.
///
/// # Errors
/// Returns an error if the JSON syntax is invalid or inner `TonaRackState` deserialization fails.
pub fn project_state_from_json_with_registry(
    json: &str,
    registry: &ModuleRegistry,
) -> Result<ProjectState, String> {
    let raw_project = serde_json::from_str::<RawProjectState>(json)
        .map_err(|err| format!("Failed to parse ProjectState envelope: {err}"))?;
    let data = tonarack_state_from_raw(raw_project.data, registry)?;
    Ok(ProjectState {
        name: raw_project.name,
        version: raw_project.version,
        data,
    })
}
