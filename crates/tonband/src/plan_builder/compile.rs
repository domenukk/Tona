//! Off-RT compilation pipeline for [`CompiledTopologyPlan`].

use alloc::{vec, vec::Vec};

use hashbrown::{HashMap, HashSet};

use super::{
    BufferSlotPlan, CompiledTopologyPlan, MIN_PORT_MAP_CAPACITY, PdcDelayAssignment,
    PlanVerificationError, TopologyBuildInput, TopologyNodeSpec, pdc_delay_capacity,
};
use crate::{
    commands::RenderWire,
    dsp::DelayLine,
    engine::types::{BufferRef, NodeAllocation},
    graph::{
        DataType, DenseNodeId, ExecutionUnit, NodeDefinition, NodeId, NodeSubsystemRole, PortType,
        RenderExecutionUnit, RenderSubsystemMask, Wire,
    },
    scheduler::GraphScheduler,
};

struct PdcBuildTables {
    assignments: Vec<PdcDelayAssignment>,
    staged_frames: Vec<Option<HashMap<usize, u32>>>,
    staged_delays: Vec<Option<HashMap<usize, Option<DelayLine>>>>,
    staged_incoming_wires: Vec<Option<Vec<RenderWire>>>,
}

struct PdcGraphMeta<'a> {
    hw_channels: usize,
    incoming: &'a [Vec<(DenseNodeId, usize)>],
    node_latencies: &'a [u32],
    node_input_counts: &'a [usize],
}

struct PdcAccumulator {
    path_latency: Vec<u32>,
    assignments: Vec<PdcDelayAssignment>,
    staged_frames: Vec<Option<HashMap<usize, u32>>>,
    staged_delays: Vec<Option<HashMap<usize, Option<DelayLine>>>>,
}

/// Compiles and verifies an immutable [`CompiledTopologyPlan`] completely off the RT thread.
///
/// Always calls [`CompiledTopologyPlan::verify`] before returning.
///
/// # Errors
/// Returns [`PlanVerificationError`] if the compiled plan violates any structural invariant.
pub fn compile_topology_plan(
    input: &TopologyBuildInput,
) -> Result<CompiledTopologyPlan, PlanVerificationError> {
    let hw_channels = input.hardware_channels.max(1);
    let mut max_dense = 0usize;
    for node in &input.nodes {
        max_dense = max_dense.max(node.dense_id + 1);
    }
    let slot_count = input.dense_slot_count.max(max_dense);

    let mut dense_to_id: Vec<Option<NodeId>> = vec![None; slot_count];
    let mut node_latencies: Vec<u32> = vec![0; slot_count];
    let mut node_input_counts: Vec<usize> = vec![0; slot_count];
    let mut definitions: Vec<Option<&NodeDefinition>> = vec![None; slot_count];
    let mut id_to_dense: HashMap<NodeId, DenseNodeId> = HashMap::with_capacity(input.nodes.len());
    let mut sorted_specs: Vec<&TopologyNodeSpec> = input.nodes.iter().collect();
    sorted_specs.sort_unstable_by_key(|spec| spec.dense_id);

    let mut all_node_ids = Vec::with_capacity(sorted_specs.len());
    let mut non_clusterable = HashSet::new();
    for spec in &sorted_specs {
        dense_to_id[spec.dense_id] = Some(spec.id);
        node_latencies[spec.dense_id] = spec.latency_samples;
        node_input_counts[spec.dense_id] = spec.definition.inputs.len();
        definitions[spec.dense_id] = Some(&spec.definition);
        id_to_dense.insert(spec.id, spec.dense_id);
        all_node_ids.push(spec.id);
        if !spec.can_cluster || input.master_output_node == Some(spec.dense_id) {
            non_clusterable.insert(spec.id);
        }
    }

    let forward_wires: Vec<Wire> = input
        .wires
        .iter()
        .filter(|w| !w.feedback)
        .map(|w| Wire {
            output_node: w.source,
            output_port: w.source_port,
            input_node: w.target,
            input_port: w.target_port,
        })
        .collect();

    let mut scheduler = GraphScheduler::new();
    scheduler.non_clusterable = non_clusterable;
    scheduler.analyze_graph(&all_node_ids, &forward_wires);

    let execution_layers = map_execution_layers(&scheduler.execution_order, &id_to_dense);
    let location_map = GraphScheduler::build_node_location_map(&scheduler.execution_order);

    let mut wires = Vec::with_capacity(input.wires.len());
    for wire in &input.wires {
        let mut resolved = wire.clone();
        if !resolved.feedback
            && id_to_dense.contains_key(&resolved.source)
            && id_to_dense.contains_key(&resolved.target)
            && GraphScheduler::is_feedback_wire_with_map(
                &location_map,
                &resolved.source,
                &resolved.target,
            )
        {
            resolved.feedback = true;
        }
        wires.push(resolved);
    }

    let buffer_slots = build_buffer_slot_plan(
        slot_count,
        &wires,
        &id_to_dense,
        &definitions,
        input.master_output_node,
    );

    let pdc_tables = compute_pdc_assignments(
        slot_count,
        hw_channels,
        &execution_layers,
        &wires,
        &id_to_dense,
        &node_latencies,
        &node_input_counts,
    );

    let active_nodes = compute_plan_active_nodes(
        slot_count,
        &sorted_specs,
        &wires,
        &id_to_dense,
        input.master_output_node,
        input.subsystem_mask,
    );

    let staged_committed_wires = wires.clone();
    let plan = CompiledTopologyPlan {
        plan_generation: input.plan_generation,
        execution_layers,
        wires,
        dense_to_id,
        node_latencies,
        node_input_counts,
        pdc_input_delays: pdc_tables.assignments,
        buffer_slots,
        active_nodes,
        master_output_node: input.master_output_node,
        hardware_channels: hw_channels,
        staged_committed_wires,
        staged_input_delay_frames: pdc_tables.staged_frames,
        staged_input_delays: pdc_tables.staged_delays,
        staged_incoming_wires: pdc_tables.staged_incoming_wires,
    };
    plan.verify()?;
    Ok(plan)
}

fn map_execution_layers(
    order: &[Vec<ExecutionUnit>],
    id_to_dense: &HashMap<NodeId, DenseNodeId>,
) -> Vec<Vec<RenderExecutionUnit>> {
    order
        .iter()
        .map(|layer| {
            layer
                .iter()
                .filter_map(|unit| match unit {
                    ExecutionUnit::Node(id) => {
                        id_to_dense.get(id).copied().map(RenderExecutionUnit::Node)
                    }
                    ExecutionUnit::Chain(chain) => {
                        let dense_chain: Vec<DenseNodeId> = chain
                            .iter()
                            .filter_map(|id| id_to_dense.get(id).copied())
                            .collect();
                        if dense_chain.is_empty() {
                            None
                        } else {
                            Some(RenderExecutionUnit::Chain(dense_chain))
                        }
                    }
                })
                .collect()
        })
        .collect()
}

fn build_buffer_slot_plan(
    slot_count: usize,
    wires: &[RenderWire],
    id_to_dense: &HashMap<NodeId, DenseNodeId>,
    definitions: &[Option<&NodeDefinition>],
    master_output_node: Option<DenseNodeId>,
) -> BufferSlotPlan {
    let mut pin_maps: Vec<Option<HashMap<(bool, usize), BufferRef>>> = vec![None; slot_count];
    let mut audio_counter = 0usize;
    let mut midi_counter = 0usize;
    let mut control_counter = 0usize;
    let mut feedback_buffer_indices = Vec::new();

    for wire in wires {
        let Some(&src_dense) = id_to_dense.get(&wire.source) else {
            continue;
        };
        let Some(&tgt_dense) = id_to_dense.get(&wire.target) else {
            continue;
        };

        let src_map = pin_maps[src_dense]
            .get_or_insert_with(|| HashMap::with_capacity(MIN_PORT_MAP_CAPACITY));
        let out_ref = if let Some(&existing) = src_map.get(&(true, wire.source_port)) {
            existing
        } else {
            let dtype = definitions
                .get(src_dense)
                .and_then(|d| *d)
                .and_then(|def| def.outputs.get(wire.source_port))
                .and_then(|port| port.data_types.first().copied())
                .unwrap_or(DataType::Audio);
            let allocated = allocate_slot_for_type(
                dtype,
                &mut audio_counter,
                &mut midi_counter,
                &mut control_counter,
            );
            src_map.insert((true, wire.source_port), allocated);
            allocated
        };

        let target_ref = if wire.feedback {
            if let BufferRef::Audio(idx) = out_ref {
                if !feedback_buffer_indices.contains(&idx) {
                    feedback_buffer_indices.push(idx);
                }
                BufferRef::Feedback(idx)
            } else {
                out_ref
            }
        } else {
            out_ref
        };

        let tgt_map = pin_maps[tgt_dense]
            .get_or_insert_with(|| HashMap::with_capacity(MIN_PORT_MAP_CAPACITY));
        tgt_map.insert((false, wire.target_port), target_ref);
    }

    if let Some(master_dense) = master_output_node
        && let Some(Some(def)) = definitions.get(master_dense)
    {
        let master_map = pin_maps[master_dense]
            .get_or_insert_with(|| HashMap::with_capacity(MIN_PORT_MAP_CAPACITY));
        for (port_idx, port) in def.outputs.iter().enumerate() {
            if !master_map.contains_key(&(true, port_idx)) {
                let is_audio = port.data_types.is_empty() || port.data_types[0] == DataType::Audio;
                if is_audio {
                    let idx = audio_counter;
                    audio_counter += 1;
                    master_map.insert((true, port_idx), BufferRef::Audio(idx));
                }
            }
        }
    }

    let mut node_allocations = vec![None; slot_count];
    for (dense_id, def_opt) in definitions.iter().enumerate() {
        let Some(def) = def_opt else {
            continue;
        };
        let mut inputs = Vec::with_capacity(def.inputs.len());
        for (port_idx, port) in def.inputs.iter().enumerate() {
            let assigned = pin_maps[dense_id]
                .as_ref()
                .and_then(|m| m.get(&(false, port_idx)).copied())
                .unwrap_or(BufferRef::Empty);
            if assigned != BufferRef::Empty {
                inputs.push(assigned);
            } else if port.data_types.contains(&DataType::Midi) {
                let idx = midi_counter;
                midi_counter += 1;
                inputs.push(BufferRef::Midi(idx));
            } else if port.required == PortType::Optional || port.data_types.is_empty() {
                inputs.push(BufferRef::Empty);
            } else {
                let dtype = port.data_types[0];
                let has_control = port.data_types.contains(&DataType::Control);
                let ref_val = match dtype {
                    DataType::Midi => {
                        let idx = midi_counter;
                        midi_counter += 1;
                        BufferRef::Midi(idx)
                    }
                    DataType::Control => BufferRef::Empty,
                    _ if has_control => BufferRef::Empty,
                    _ => {
                        let idx = audio_counter;
                        audio_counter += 1;
                        BufferRef::Audio(idx)
                    }
                };
                inputs.push(ref_val);
            }
        }

        let mut outputs = Vec::with_capacity(def.outputs.len());
        for port_idx in 0..def.outputs.len() {
            let assigned = pin_maps[dense_id]
                .as_ref()
                .and_then(|m| m.get(&(true, port_idx)).copied())
                .unwrap_or(BufferRef::Empty);
            outputs.push(assigned);
        }

        node_allocations[dense_id] = Some(NodeAllocation {
            inputs,
            outputs,
            first_fx_track_id: None,
            output_track_id: None,
        });
    }

    BufferSlotPlan {
        node_allocations,
        audio_buffer_count: audio_counter,
        midi_buffer_count: midi_counter,
        control_buffer_count: control_counter,
        feedback_buffer_indices,
    }
}

const fn allocate_slot_for_type(
    dtype: DataType,
    audio_counter: &mut usize,
    midi_counter: &mut usize,
    control_counter: &mut usize,
) -> BufferRef {
    match dtype {
        DataType::Midi => {
            let idx = *midi_counter;
            *midi_counter += 1;
            BufferRef::Midi(idx)
        }
        DataType::Control => {
            let idx = *control_counter;
            *control_counter += 1;
            BufferRef::Control(idx)
        }
        _ => {
            let idx = *audio_counter;
            *audio_counter += 1;
            BufferRef::Audio(idx)
        }
    }
}

fn compute_pdc_assignments(
    slot_count: usize,
    hw_channels: usize,
    execution_layers: &[Vec<RenderExecutionUnit>],
    wires: &[RenderWire],
    id_to_dense: &HashMap<NodeId, DenseNodeId>,
    node_latencies: &[u32],
    node_input_counts: &[usize],
) -> PdcBuildTables {
    let mut incoming: Vec<Vec<(DenseNodeId, usize)>> = vec![Vec::new(); slot_count];
    let mut staged_incoming_wires: Vec<Option<Vec<RenderWire>>> = vec![None; slot_count];
    for wire in wires {
        if let Some(&tgt) = id_to_dense.get(&wire.target)
            && tgt < slot_count
        {
            staged_incoming_wires[tgt]
                .get_or_insert_with(|| Vec::with_capacity(MIN_PORT_MAP_CAPACITY))
                .push(wire.clone());
        }
        if wire.feedback {
            continue;
        }
        if let (Some(&src), Some(&tgt)) =
            (id_to_dense.get(&wire.source), id_to_dense.get(&wire.target))
            && src < slot_count
            && tgt < slot_count
        {
            incoming[tgt].push((src, wire.target_port));
        }
    }

    let meta = PdcGraphMeta {
        hw_channels,
        incoming: &incoming,
        node_latencies,
        node_input_counts,
    };
    let mut acc = PdcAccumulator {
        path_latency: vec![0; slot_count],
        assignments: Vec::new(),
        staged_frames: vec![None; slot_count],
        staged_delays: vec![None; slot_count],
    };

    for layer in execution_layers {
        for unit in layer {
            match unit {
                RenderExecutionUnit::Node(dense_id) => {
                    assign_node_pdc(*dense_id, &meta, &mut acc);
                }
                RenderExecutionUnit::Chain(chain) => {
                    for &dense_id in chain {
                        assign_node_pdc(dense_id, &meta, &mut acc);
                    }
                }
            }
        }
    }

    PdcBuildTables {
        assignments: acc.assignments,
        staged_frames: acc.staged_frames,
        staged_delays: acc.staged_delays,
        staged_incoming_wires,
    }
}

fn assign_node_pdc(dense_id: DenseNodeId, meta: &PdcGraphMeta<'_>, acc: &mut PdcAccumulator) {
    let mut max_input_lat = 0u32;
    for &(src_dense, _) in &meta.incoming[dense_id] {
        max_input_lat = max_input_lat.max(acc.path_latency[src_dense]);
    }

    let input_count = meta.node_input_counts[dense_id];
    let map_cap = input_count.max(MIN_PORT_MAP_CAPACITY);
    if !meta.incoming[dense_id].is_empty() {
        acc.staged_frames[dense_id].get_or_insert_with(|| HashMap::with_capacity(map_cap));
        acc.staged_delays[dense_id].get_or_insert_with(|| HashMap::with_capacity(map_cap));
    }

    for &(src_dense, target_port) in &meta.incoming[dense_id] {
        let src_lat = acc.path_latency[src_dense];
        if src_lat < max_input_lat && target_port < input_count {
            let needed = max_input_lat - src_lat;
            let cap = pdc_delay_capacity(needed, meta.hw_channels);
            let mut delay_line = DelayLine::new(cap);
            delay_line.set_delay(((needed as usize).saturating_mul(meta.hw_channels)) as f32);
            acc.assignments.push(PdcDelayAssignment {
                target_dense: dense_id,
                target_port,
                delay_samples: needed,
                delay_line,
            });
            acc.staged_frames[dense_id]
                .get_or_insert_with(|| HashMap::with_capacity(map_cap))
                .insert(target_port, needed);
            acc.staged_delays[dense_id]
                .get_or_insert_with(|| HashMap::with_capacity(map_cap))
                .insert(target_port, None);
        }
    }

    acc.path_latency[dense_id] = max_input_lat.saturating_add(meta.node_latencies[dense_id]);
}

fn compute_plan_active_nodes(
    slot_count: usize,
    specs: &[&TopologyNodeSpec],
    wires: &[RenderWire],
    id_to_dense: &HashMap<NodeId, DenseNodeId>,
    master_output_node: Option<DenseNodeId>,
    mask: RenderSubsystemMask,
) -> Vec<bool> {
    if slot_count == 0 {
        return Vec::new();
    }
    let audio_enabled = mask.contains(RenderSubsystemMask::AUDIO_OUT);
    let mut has_disabled_or_bypassed = mask != RenderSubsystemMask::LIVE_ALL;
    let mut has_explicit_audio_root = master_output_node.is_some();

    for spec in specs {
        if spec.subsystem_role == NodeSubsystemRole::AudioSink {
            has_explicit_audio_root = true;
        }
        if spec.subsystem_role != NodeSubsystemRole::PureProcessor
            && (!spec.subsystem_role.is_enabled_in(mask) || spec.bypassed)
        {
            has_disabled_or_bypassed = true;
        }
        if Some(spec.dense_id) == master_output_node && (!audio_enabled || spec.bypassed) {
            has_disabled_or_bypassed = true;
        }
    }

    if !has_disabled_or_bypassed {
        let mut active = vec![false; slot_count];
        for spec in specs {
            active[spec.dense_id] = true;
        }
        return active;
    }

    let mut has_outgoing = vec![false; slot_count];
    for wire in wires {
        if !wire.feedback
            && let Some(&src) = id_to_dense.get(&wire.source)
            && src < slot_count
        {
            has_outgoing[src] = true;
        }
    }

    let mut active = vec![false; slot_count];
    for spec in specs {
        if Some(spec.dense_id) == master_output_node
            && audio_enabled
            && spec.subsystem_role.is_enabled_in(mask)
            && !spec.bypassed
        {
            active[spec.dense_id] = true;
        }
        if spec.subsystem_role != NodeSubsystemRole::PureProcessor {
            if spec.subsystem_role.is_enabled_in(mask) && !spec.bypassed {
                active[spec.dense_id] = true;
            }
        } else if !has_explicit_audio_root
            && audio_enabled
            && !has_outgoing[spec.dense_id]
            && !spec.bypassed
        {
            active[spec.dense_id] = true;
        }
    }

    let mut changed = true;
    while changed {
        changed = false;
        for wire in wires {
            if let (Some(&src), Some(&tgt)) =
                (id_to_dense.get(&wire.source), id_to_dense.get(&wire.target))
                && src < slot_count
                && tgt < slot_count
                && active[tgt]
                && !active[src]
            {
                active[src] = true;
                changed = true;
            }
        }
    }
    active
}
