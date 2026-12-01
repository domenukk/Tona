//! Preset graph sanitization and cached structural port/reachability validation.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Mutex, OnceLock},
};

use audio_engine::graph::{NodeDefinition, PortDefinition};
use bevy::prelude::*;
use uuid::Uuid;

use crate::core::{
    module::{ModuleRegistry, TonaRackModule},
    state::{NodeData, TonaRackState, WireData},
};

type CachedDefKey = (&'static str, &'static str, usize);

/// Process-wide cache of static `NodeDefinition` descriptors keyed by module identity,
/// avoiding throwaway DSP engine allocations and sample-file decodes during preset validation.
static STATIC_NODE_DEF_CACHE: OnceLock<Mutex<HashMap<CachedDefKey, NodeDefinition>>> =
    OnceLock::new();

/// Returns true when a module's port topology can change based on persisted `NodeData`.
fn has_state_dependent_ports(canonical_name: &str) -> bool {
    matches!(
        canonical_name,
        "Mult" | "Mixer" | "Universal Sequencer" | "CLAP Host" | "ClapHost" | "VST3 Host"
    )
}

/// Resolves a module's `NodeDefinition`, reusing a cached static descriptor whenever the
/// module's ports do not depend on instance state.
fn resolve_node_definition(module: &dyn TonaRackModule, node: &NodeData) -> NodeDefinition {
    let canonical = module.name();
    if has_state_dependent_ports(canonical) {
        return module.spawn_audio_node_with_state(Some(node)).definition();
    }

    let key: CachedDefKey = (
        canonical,
        module.category(),
        module.documentation().as_ptr() as usize,
    );
    let cache = STATIC_NODE_DEF_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let cached = match cache.lock() {
        Ok(guard) => guard.get(&key).cloned(),
        Err(poisoned) => {
            warn!("Static NodeDefinition cache mutex was poisoned; recovering");
            poisoned.into_inner().get(&key).cloned()
        }
    };
    if let Some(def) = cached {
        return def;
    }

    let fresh = module.spawn_audio_node().definition();
    match cache.lock() {
        Ok(mut guard) => {
            guard.insert(key, fresh.clone());
        }
        Err(poisoned) => {
            warn!("Static NodeDefinition cache mutex was poisoned during insert; recovering");
            poisoned.into_inner().insert(key, fresh.clone());
        }
    }
    fresh
}

/// Sanitizes a loaded state by removing duplicate connections on any input or output port.
pub fn sanitize_connections(state: &mut TonaRackState) {
    let mut seen_inputs = HashSet::with_capacity(state.wires.len());
    let mut seen_outputs = HashSet::with_capacity(state.wires.len());
    let mut wires_to_keep = Vec::with_capacity(state.wires.len());

    let wires = std::mem::take(&mut state.wires);

    for wire in wires {
        let in_key = (wire.dest_node, wire.dest_port.clone());
        let out_key = (wire.source_node, wire.source_port.clone());
        if seen_inputs.contains(&in_key) || seen_outputs.contains(&out_key) {
            warn!(
                "Sanitization: Removing duplicate port connection {:?}:'{}' -> {:?}:'{}'",
                wire.source_node, wire.source_port, wire.dest_node, wire.dest_port
            );
        } else {
            seen_inputs.insert(in_key);
            seen_outputs.insert(out_key);
            wires_to_keep.push(wire);
        }
    }
    state.wires = wires_to_keep;
}

/// Borrowed connectivity index over `state.wires` for zero-clone port validation.
struct WireConnectivity<'a> {
    connected_inputs: HashSet<(Uuid, &'a str)>,
    connected_outputs: HashSet<(Uuid, &'a str)>,
    backwards_adjacency: HashMap<Uuid, Vec<Uuid>>,
}

/// Builds connectivity maps from the wire list.
fn build_wire_connectivity(wires: &[WireData]) -> WireConnectivity<'_> {
    let mut connectivity = WireConnectivity {
        connected_inputs: HashSet::with_capacity(wires.len()),
        connected_outputs: HashSet::with_capacity(wires.len()),
        backwards_adjacency: HashMap::new(),
    };

    for wire in wires {
        connectivity
            .connected_outputs
            .insert((wire.source_node, wire.source_port.as_str()));
        connectivity
            .connected_inputs
            .insert((wire.dest_node, wire.dest_port.as_str()));
        connectivity
            .backwards_adjacency
            .entry(wire.dest_node)
            .or_default()
            .push(wire.source_node);
    }

    connectivity
}

/// Validates that all required ports on a node are connected, respecting port groups.
fn validate_node_ports(
    id: Uuid,
    name: &str,
    def: &NodeDefinition,
    connectivity: &WireConnectivity<'_>,
) -> Result<(), String> {
    validate_port_group(
        id,
        name,
        &def.inputs,
        &connectivity.connected_inputs,
        "input",
    )?;
    validate_port_group(
        id,
        name,
        &def.outputs,
        &connectivity.connected_outputs,
        "output",
    )?;
    Ok(())
}

/// Validates a set of ports (inputs or outputs), checking required ports and port groups.
fn validate_port_group(
    id: Uuid,
    name: &str,
    ports: &[PortDefinition],
    connected: &HashSet<(Uuid, &str)>,
    direction: &str,
) -> Result<(), String> {
    let mut groups: HashMap<&str, (bool, bool)> = HashMap::new();

    for port in ports {
        if let Some(prefix) = get_port_group(&port.name) {
            let entry = groups.entry(prefix).or_insert((false, false));
            if port.required.is_mandatory() {
                entry.0 = true;
            }
            if connected.contains(&(id, port.name.as_str())) {
                entry.1 = true;
            }
        } else if port.required.is_mandatory() {
            let is_connected = connected.contains(&(id, port.name.as_str()))
                || (port.name == "in" && connected.contains(&(id, "input")))
                || (port.name == "input" && connected.contains(&(id, "in")));
            if !is_connected {
                return Err(format!(
                    "Node '{name}' (ID: {id:?}) missing required {direction} on port '{}'",
                    port.name
                ));
            }
        }
    }

    for (prefix, (required, is_connected)) in groups {
        if required && !is_connected {
            return Err(format!(
                "Node '{name}' (ID: {id:?}) missing required connection for {direction} group '{prefix}_*'",
            ));
        }
    }

    Ok(())
}

/// Checks that all nodes can reach an `Output` node via backward traversal.
fn check_graph_reachability(
    state: &TonaRackState,
    output_node_ids: &[Uuid],
    backwards_adjacency: &HashMap<Uuid, Vec<Uuid>>,
) -> Result<(), String> {
    let mut reachable = HashSet::with_capacity(state.nodes.len());
    let mut queue: VecDeque<Uuid> = output_node_ids.iter().copied().collect();

    while let Some(current) = queue.pop_front() {
        if reachable.insert(current)
            && let Some(parents) = backwards_adjacency.get(&current)
        {
            for &parent in parents {
                queue.push_back(parent);
            }
        }
    }

    for id in state.nodes.keys() {
        if let Some(node) = state.nodes.get(id)
            && !reachable.contains(id)
            && node.state.module_name() != "SamplingRecorder"
            && node.state.module_name() != "MidiOutput"
        {
            let name = node.state.module_name();
            return Err(format!(
                "Node '{name}' (ID: {id:?}) is orphaned and does not reach any 'Output' node."
            ));
        }
    }

    Ok(())
}

/// Warns if any `Output` node has no `Visualizer` in its ancestry.
fn check_visualizer_requirements(
    state: &TonaRackState,
    output_node_ids: &[Uuid],
    backwards_adjacency: &HashMap<Uuid, Vec<Uuid>>,
) {
    for &output_id in output_node_ids {
        let mut visited = HashSet::new();
        let mut visualizer_found = false;
        let mut queue = VecDeque::new();
        queue.push_back(output_id);

        while let Some(current) = queue.pop_front() {
            if visited.insert(current) {
                if let Some(node) = state.nodes.get(&current)
                    && node.state.module_name() == "Visualizer"
                {
                    visualizer_found = true;
                    break;
                }
                if let Some(parents) = backwards_adjacency.get(&current) {
                    for &parent in parents {
                        queue.push_back(parent);
                    }
                }
            }
        }

        if !visualizer_found {
            warn!(
                "Output node (ID: {output_id:?}) has no Visualizer in its ancestry. All outputs should be visualized."
            );
        }
    }
}

/// Validates patch graph integrity, structural port connectivity, and output reachability of a preset `TonaRackState`.
///
/// # Errors
///
/// Returns an error if graph integrity invariants (bounds/self-loops), duplicate port wires,
/// unknown modules, missing mandatory ports, missing `Output` nodes, or orphaned nodes are detected.
pub fn validate_preset_state(
    state: &TonaRackState,
    registry: &ModuleRegistry,
) -> Result<(), String> {
    crate::core::state_serde::validate_patch_graph_integrity(state, registry)?;

    let mut seen_out: HashSet<(Uuid, &str)> = HashSet::with_capacity(state.wires.len());
    let mut seen_in: HashSet<(Uuid, &str)> = HashSet::with_capacity(state.wires.len());
    for wire in &state.wires {
        if !seen_out.insert((wire.source_node, wire.source_port.as_str())) {
            return Err(format!(
                "Output port {:?}:'{}' is connected more than once.",
                wire.source_node, wire.source_port
            ));
        }
        if !seen_in.insert((wire.dest_node, wire.dest_port.as_str())) {
            return Err(format!(
                "Input port {:?}:'{}' is connected more than once.",
                wire.dest_node, wire.dest_port
            ));
        }
    }

    let connectivity = build_wire_connectivity(&state.wires);

    let mut output_node_ids = Vec::new();
    for (id, node) in &state.nodes {
        let name = node.state.module_name();
        let module = registry
            .get(name)
            .ok_or_else(|| format!("Node '{name}' (ID: {id:?}) uses an unknown module type."))?;

        let def = resolve_node_definition(module, node);
        if name == "Output" {
            output_node_ids.push(*id);
        }
        validate_node_ports(*id, name, &def, &connectivity)?;
    }

    if output_node_ids.is_empty() {
        return Err("Preset must contain at least one 'Output' node.".to_string());
    }

    check_graph_reachability(state, &output_node_ids, &connectivity.backwards_adjacency)?;
    check_visualizer_requirements(state, &output_node_ids, &connectivity.backwards_adjacency);

    Ok(())
}

fn get_port_group(name: &str) -> Option<&str> {
    let idx = name.rfind('_')?;
    let suffix = &name[idx + 1..];
    if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
        let prefix = &name[..idx];
        if prefix == "midi_drums" || prefix == "midi_synth" {
            return Some("midi_out");
        }
        return Some(prefix);
    }
    None
}
