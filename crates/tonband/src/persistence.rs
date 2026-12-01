use alloc::{collections::BTreeMap, string::String, vec::Vec};

use hashbrown::HashMap;
use serde::{Deserialize, Serialize};

use crate::graph::{NodeDefinition, NodeId, Wire};

/// Serializes a `NodeId`-keyed node map in a deterministic, key-sorted order.
///
/// `SerializedGraph::nodes` is stored as a `HashMap` for O(1) lookup, but `HashMap`
/// iteration order is randomized per process, which would make saved graph files
/// non-reproducible (the same graph would serialize to different byte streams across
/// runs). Serializing through a `BTreeMap` (`NodeId` implements `Ord` via its inner
/// `Uuid`) yields a stable, sorted key order without changing the in-memory type or any
/// consumer of the field. Deserialization is unaffected and still targets the `HashMap`.
fn serialize_nodes_sorted<S>(
    nodes: &HashMap<NodeId, SerializedNode>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    nodes
        .iter()
        .collect::<BTreeMap<_, _>>()
        .serialize(serializer)
}

/// A serialized representation of the audio graph.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
#[cfg_attr(feature = "bevy", reflect(opaque))]
pub struct SerializedGraph {
    #[serde(serialize_with = "serialize_nodes_sorted")]
    pub nodes: HashMap<NodeId, SerializedNode>,
    pub wires: Vec<SerializedWire>,
}

/// A serialized representation of a node.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
#[cfg_attr(feature = "bevy", reflect(opaque))]
pub struct SerializedNode {
    /// The type of the module (e.g. "Oscillator", "Gain").
    pub module_type: String,
    /// Parameter values (name -> value).
    pub parameters: HashMap<String, f32>,
}

/// A serialized representation of a wire.
/// Uses string names for ports to be robust against index changes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
#[cfg_attr(feature = "bevy", reflect(opaque))]
pub struct SerializedWire {
    pub source_node: NodeId,
    pub source_port: String,
    pub target_node: NodeId,
    pub target_port: String,
}

impl SerializedGraph {
    /// resolves wires to indices using provided definitions.
    ///
    /// # Errors
    ///
    /// Returns `Err` with a descriptive message if a wire references a node that
    /// is missing from `definitions`, or if a referenced source/target port name
    /// does not exist on the corresponding node definition.
    pub fn resolve_wires(
        &self,
        definitions: &HashMap<NodeId, NodeDefinition>,
    ) -> Result<Vec<Wire>, String> {
        let mut wires = Vec::new();
        for w in &self.wires {
            let src_def = definitions.get(&w.source_node).ok_or_else(|| {
                crate::logging::error!("[resolve_wires] Missing source node {:?}", w.source_node);
                alloc::format!("[resolve_wires] Missing source node {:?}", w.source_node)
            })?;
            let tgt_def = definitions.get(&w.target_node).ok_or_else(|| {
                crate::logging::error!("[resolve_wires] Missing target node {:?}", w.target_node);
                alloc::format!("[resolve_wires] Missing target node {:?}", w.target_node)
            })?;
            let output_port = src_def
                .outputs
                .iter()
                .position(|p| p.name == w.source_port)
                .or_else(|| {
                    if (src_def.name == "Mixer" || src_def.name == "master_bus")
                        && w.source_port.starts_with("out")
                    {
                        src_def.outputs.iter().position(|p| p.name == "out")
                    } else if src_def.name == "Sequencer" && w.source_port == "midi_out" {
                        src_def.outputs.iter().position(|p| p.name == "midi_out_0")
                    } else {
                        None
                    }
                })
                .ok_or_else(|| {
                    crate::logging::error!(
                        "[resolve_wires] Missing source port '{}' on node {:?}",
                        w.source_port,
                        w.source_node
                    );
                    alloc::format!(
                        "[resolve_wires] Missing source port '{}' on node {:?}",
                        w.source_port,
                        w.source_node
                    )
                })?;
            let input_port = tgt_def
                .inputs
                .iter()
                .position(|p| p.name == w.target_port)
                .ok_or_else(|| {
                    crate::logging::error!(
                        "[resolve_wires] Missing target port '{}' on node {:?}",
                        w.target_port,
                        w.target_node
                    );
                    alloc::format!(
                        "[resolve_wires] Missing target port '{}' on node {:?}",
                        w.target_port,
                        w.target_node
                    )
                })?;
            wires.push(Wire {
                output_node: w.source_node,
                output_port,
                input_node: w.target_node,
                input_port,
            });
        }
        Ok(wires)
    }
}

/// Compiles a serialized graph topology into a renderable format.
/// Returns the list of render wires and the execution order.
///
/// # Errors
///
/// Returns `Err` with a descriptive message if any wire references a node that
/// is missing from `definitions`, or if a referenced source/target port name
/// cannot be resolved against the corresponding node definition.
pub fn compile_topology(
    nodes: &[NodeId],
    wires: &[SerializedWire],
    definitions: &[(NodeId, NodeDefinition)],
) -> Result<
    (
        Vec<crate::commands::RenderWire>,
        Vec<Vec<crate::graph::ExecutionUnit>>,
    ),
    String,
> {
    let definitions_map: HashMap<NodeId, &NodeDefinition> =
        definitions.iter().map(|(id, def)| (*id, def)).collect();

    let engine_wires = resolve_wire_list(wires, &definitions_map, "compile_topology")?;

    let mut scheduler = crate::scheduler::GraphScheduler::default();
    let mut non_clusterable = hashbrown::HashSet::new();
    for (id, def) in definitions {
        if def.outputs.is_empty()
            || def.outputs.len() > 1
            || def.name == "Mult"
            || def.name == "MasterBus"
            || def.name == "Mixer"
            || def.name == "Visualizer"
            || def.name == "Output"
            || def.name == "CV Out"
            || def.name == "DiskWriter"
            || def.name == "SamplingRecorder"
            || def.name == "MidiOutput"
            || def.name.ends_with("Meter")
            || def.name.ends_with("Analyzer")
        {
            non_clusterable.insert(*id);
        }
    }
    scheduler.non_clusterable = non_clusterable;
    scheduler.analyze_graph(nodes, &engine_wires);

    let node_layer = build_node_layer_index(&scheduler.execution_order);
    let render_wires = classify_feedback_wires(&engine_wires, &node_layer);

    Ok((render_wires, scheduler.execution_order.clone()))
}

/// Resolves a list of serialized wires into engine wires using node definitions.
fn resolve_wire_list(
    wires: &[SerializedWire],
    definitions_map: &HashMap<NodeId, &NodeDefinition>,
    context: &str,
) -> Result<Vec<Wire>, String> {
    let mut engine_wires = Vec::new();
    for w in wires {
        engine_wires.push(resolve_serialized_wire(w, definitions_map, context)?);
    }
    Ok(engine_wires)
}

/// Resolves a single serialized wire to an engine wire.
fn resolve_serialized_wire(
    w: &SerializedWire,
    definitions_map: &HashMap<NodeId, &NodeDefinition>,
    context: &str,
) -> Result<Wire, String> {
    let src_def = definitions_map.get(&w.source_node).ok_or_else(|| {
        crate::logging::error!("[{context}] Missing source node {:?}", w.source_node);
        alloc::format!("[{context}] Missing source node {:?}", w.source_node)
    })?;
    let tgt_def = definitions_map.get(&w.target_node).ok_or_else(|| {
        crate::logging::error!("[{context}] Missing target node {:?}", w.target_node);
        alloc::format!("[{context}] Missing target node {:?}", w.target_node)
    })?;
    let output_port = src_def
        .outputs
        .iter()
        .position(|p| p.name == w.source_port)
        .or_else(|| {
            if (src_def.name == "Mixer" || src_def.name == "master_bus")
                && w.source_port.starts_with("out")
            {
                src_def.outputs.iter().position(|p| p.name == "out")
            } else if src_def.name == "Sequencer" && w.source_port == "midi_out" {
                src_def.outputs.iter().position(|p| p.name == "midi_out_0")
            } else {
                None
            }
        })
        .ok_or_else(|| {
            crate::logging::error!(
                "[{context}] Missing source port '{}' on node {:?}",
                w.source_port,
                w.source_node
            );
            alloc::format!(
                "[{context}] Missing source port '{}' on node {:?}",
                w.source_port,
                w.source_node
            )
        })?;
    let input_port = tgt_def
        .inputs
        .iter()
        .position(|p| p.name == w.target_port)
        .ok_or_else(|| {
            crate::logging::error!(
                "[{context}] Missing target port '{}' on node {:?}",
                w.target_port,
                w.target_node
            );
            alloc::format!(
                "[{context}] Missing target port '{}' on node {:?}",
                w.target_port,
                w.target_node
            )
        })?;
    Ok(Wire {
        output_node: w.source_node,
        output_port,
        input_node: w.target_node,
        input_port,
    })
}

/// Builds a map from node ID to its execution layer index.
fn build_node_layer_index(
    execution_order: &[Vec<crate::graph::ExecutionUnit>],
) -> hashbrown::HashMap<NodeId, usize> {
    let mut node_layer = hashbrown::HashMap::new();
    let mut seq = 0;
    for layer in execution_order {
        for unit in layer {
            match unit {
                crate::graph::ExecutionUnit::Node(id) => {
                    node_layer.insert(*id, seq);
                    seq += 1;
                }
                crate::graph::ExecutionUnit::Chain(c) => {
                    for id in c {
                        node_layer.insert(*id, seq);
                        seq += 1;
                    }
                }
            }
        }
    }
    node_layer
}

/// Classifies engine wires as feedback or forward based on layer ordering.
fn classify_feedback_wires(
    engine_wires: &[Wire],
    node_layer: &hashbrown::HashMap<NodeId, usize>,
) -> Vec<crate::commands::RenderWire> {
    engine_wires
        .iter()
        .map(|w| {
            let src_layer = node_layer.get(&w.output_node);
            let tgt_layer = node_layer.get(&w.input_node);
            let feedback = match (src_layer, tgt_layer) {
                (Some(&s), Some(&t)) => s >= t,
                _ => false,
            };

            crate::commands::RenderWire {
                source: w.output_node,
                source_port: w.output_port,
                target: w.input_node,
                target_port: w.input_port,
                feedback,
            }
        })
        .collect()
}

/// Compiles graph topology with sub-bus track grouping, verifying sub-bus summing nodes
/// execute after child track nodes and before master bus nodes.
///
/// # Errors
///
/// Returns an error if sub-bus execution ordering invariants are violated, or if topology compilation fails.
pub fn compile_subbus_topology(
    nodes: &[NodeId],
    wires: &[SerializedWire],
    definitions: &[(NodeId, NodeDefinition)],
    child_track_nodes: &[NodeId],
    subbus_sum_nodes: &[NodeId],
    master_nodes: &[NodeId],
) -> Result<Vec<Vec<crate::graph::ExecutionUnit>>, String> {
    let (_render_wires, layers) = compile_topology(nodes, wires, definitions)?;

    let node_layers = build_node_layer_index(&layers);

    let max_child_layer = child_track_nodes
        .iter()
        .filter_map(|id| node_layers.get(id))
        .copied()
        .max();

    let min_subbus_layer = subbus_sum_nodes
        .iter()
        .filter_map(|id| node_layers.get(id))
        .copied()
        .min();

    let min_master_layer = master_nodes
        .iter()
        .filter_map(|id| node_layers.get(id))
        .copied()
        .min();

    if let (Some(child_l), Some(subbus_l)) = (max_child_layer, min_subbus_layer)
        && child_l >= subbus_l
    {
        return Err(alloc::format!(
            "Sub-bus summing node layer ({subbus_l}) must execute after child track nodes ({child_l})"
        ));
    }

    if let (Some(subbus_l), Some(master_l)) = (min_subbus_layer, min_master_layer)
        && subbus_l >= master_l
    {
        return Err(alloc::format!(
            "Sub-bus summing node layer ({subbus_l}) must execute before master nodes ({master_l})"
        ));
    }

    Ok(layers)
}

#[cfg(test)]
mod subbus_topology_tests {
    use super::*;
    use crate::graph::{DataType, PortDefinition};

    fn make_def(name: &str) -> NodeDefinition {
        NodeDefinition {
            name: String::from(name),
            inputs: vec![PortDefinition::new(
                "input",
                vec![DataType::Audio],
                crate::graph::PortType::Mandatory,
                "input",
            )],
            outputs: vec![PortDefinition::new(
                "output",
                vec![DataType::Audio],
                crate::graph::PortType::Mandatory,
                "output",
            )],
        }
    }

    #[test]
    fn test_compile_subbus_topology_execution_order() {
        let child1 = NodeId::new();
        let child2 = NodeId::new();
        let subbus_sum = NodeId::new();
        let master = NodeId::new();

        let nodes = vec![child1, child2, subbus_sum, master];
        let def = make_def("AudioNode");
        let definitions = vec![
            (child1, def.clone()),
            (child2, def.clone()),
            (subbus_sum, def.clone()),
            (master, def),
        ];

        let wires = vec![
            SerializedWire {
                source_node: child1,
                source_port: String::from("output"),
                target_node: subbus_sum,
                target_port: String::from("input"),
            },
            SerializedWire {
                source_node: child2,
                source_port: String::from("output"),
                target_node: subbus_sum,
                target_port: String::from("input"),
            },
            SerializedWire {
                source_node: subbus_sum,
                source_port: String::from("output"),
                target_node: master,
                target_port: String::from("input"),
            },
        ];

        let result = compile_subbus_topology(
            &nodes,
            &wires,
            &definitions,
            &[child1, child2],
            &[subbus_sum],
            &[master],
        );

        let layers = match result {
            Ok(l) => l,
            Err(e) => panic!("Topology compilation failed: {e}"),
        };

        let node_layers = build_node_layer_index(&layers);
        let l_child1 = node_layers[&child1];
        let l_child2 = node_layers[&child2];
        let l_subbus = node_layers[&subbus_sum];
        let l_master = node_layers[&master];

        assert!(l_child1 < l_subbus);
        assert!(l_child2 < l_subbus);
        assert!(l_subbus < l_master);
    }
}
