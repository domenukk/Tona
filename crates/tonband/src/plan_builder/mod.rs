//! Off-real-time immutable topology compilation, invariant verification, and background builder.
//!
//! Compiles graph topology, single-producer buffer-slot allocations, plugin delay
//! compensation (`DelayLine` headroom `>= MIN_PDC_DELAY_CAPACITY`), and subsystem
//! reachability masks completely off the real-time audio thread. The audio thread
//! swaps a verified [`CompiledTopologyPlan`] in O(1) at a block boundary via
//! [`crate::commands::AudioCommand::ApplyCompiledPlan`] and retires displaced plans
//! and delay lines to off-RT garbage-collection queues.

#[cfg(feature = "std")]
mod background;
mod compile;

use alloc::{boxed::Box, vec, vec::Vec};
use core::fmt;

#[cfg(feature = "std")]
pub use background::{BackgroundPlanBuilder, CompiledPlanReceiver, PlanBuilderError};
pub use compile::compile_topology_plan;
use hashbrown::HashMap;

use crate::{
    commands::RenderWire,
    dsp::DelayLine,
    engine::{
        AudioThreadState,
        types::{BufferRef, NodeAllocation},
    },
    graph::{
        DenseNodeId, NodeDefinition, NodeId, NodeSubsystemRole, RenderExecutionUnit,
        RenderSubsystemMask,
    },
};

/// Minimum power-of-two sample capacity pre-allocated for every off-RT PDC [`DelayLine`].
///
/// Providing generous headroom ensures runtime plugin latency bumps up to `4096` samples
/// reuse the existing ring buffer via [`DelayLine::set_delay_crossfaded`] with zero RT allocations.
pub const MIN_PDC_DELAY_CAPACITY: usize = 4096;

/// Headroom multiplier applied when sizing a new PDC [`DelayLine`] above [`MIN_PDC_DELAY_CAPACITY`].
const PDC_HEADROOM_MULTIPLIER: usize = 2;

/// Default capacity for the off-RT compiled topology plan garbage-collection queue.
pub const DEFAULT_PLAN_GC_QUEUE_CAPACITY: usize =
    if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
        8
    } else {
        64
    };

/// Default capacity for the off-RT displaced PDC [`DelayLine`] garbage-collection queue.
pub const DEFAULT_DELAY_GC_QUEUE_CAPACITY: usize =
    if cfg!(any(target_os = "none", feature = "embedded-dsp")) {
        16
    } else {
        256
    };

/// Minimum pre-allocated port map capacity per node for zero-allocation RT PDC updates.
pub(crate) const MIN_PORT_MAP_CAPACITY: usize = 4;

/// Buffer slot type tag for audio slots during write-slot aliasing verification.
const SLOT_KIND_AUDIO: u8 = 0;
/// Buffer slot type tag for MIDI slots during write-slot aliasing verification.
const SLOT_KIND_MIDI: u8 = 1;
/// Buffer slot type tag for control slots during write-slot aliasing verification.
const SLOT_KIND_CONTROL: u8 = 2;

/// Computes the power-of-two sample capacity for a PDC [`DelayLine`] given per-channel
/// `delay_frames` and channel count `channels`, always at least [`MIN_PDC_DELAY_CAPACITY`].
#[inline]
#[must_use]
pub const fn pdc_delay_capacity(delay_frames: u32, channels: usize) -> usize {
    let ch = if channels == 0 { 1 } else { channels };
    let needed_samples = (delay_frames as usize).saturating_mul(ch);
    let with_headroom = needed_samples.saturating_mul(PDC_HEADROOM_MULTIPLIER);
    let floor = if with_headroom > MIN_PDC_DELAY_CAPACITY {
        with_headroom
    } else {
        MIN_PDC_DELAY_CAPACITY
    };
    floor.next_power_of_two()
}

/// One pre-computed plugin delay compensation assignment built off the real-time thread.
#[derive(Debug)]
pub struct PdcDelayAssignment {
    /// Dense index of the node whose input port receives compensation delay.
    pub target_dense: DenseNodeId,
    /// Input port index on `target_dense`.
    pub target_port: usize,
    /// Per-channel compensation delay in frames/samples (matches `GraphNode::latency_samples()`).
    pub delay_samples: u32,
    /// Pre-allocated delay line built off-RT with power-of-two capacity `>= MIN_PDC_DELAY_CAPACITY`.
    pub delay_line: DelayLine,
}

/// Pre-computed single-producer buffer-slot assignment for a [`CompiledTopologyPlan`].
#[derive(Debug, Clone, Default)]
pub struct BufferSlotPlan {
    /// Per-dense-node buffer-slot bindings for inputs and outputs.
    pub node_allocations: Vec<Option<NodeAllocation>>,
    /// Number of audio buffer slots required.
    pub audio_buffer_count: usize,
    /// Number of MIDI buffer slots required.
    pub midi_buffer_count: usize,
    /// Number of control buffer slots required.
    pub control_buffer_count: usize,
    /// Audio buffer slot indices carrying feedback back-edges (`Z^-1`).
    pub feedback_buffer_indices: Vec<usize>,
}

/// Structural invariant violation detected by [`CompiledTopologyPlan::verify`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanVerificationError {
    /// A non-feedback wire's source executes at or after its target.
    TopologicalViolation {
        /// Dense node ID of the wire's source.
        source: DenseNodeId,
        /// Dense node ID of the wire's target.
        target: DenseNodeId,
    },
    /// The same dense node appears more than once in `execution_layers`.
    DuplicateNode {
        /// Duplicated dense node ID.
        node: DenseNodeId,
    },
    /// Two distinct nodes in the same execution layer write to the same output buffer slot.
    WriteSlotAliasing {
        /// Execution layer index where the aliasing occurred.
        layer: usize,
        /// Colliding buffer slot reference.
        slot: BufferRef,
        /// First writer dense node ID.
        first_node: DenseNodeId,
        /// Conflicting second writer dense node ID.
        second_node: DenseNodeId,
    },
    /// A PDC delay assignment references an invalid dense node or out-of-range input port.
    InvalidPdcTarget {
        /// Target dense node ID from the assignment.
        target_dense: DenseNodeId,
        /// Target input port index from the assignment.
        target_port: usize,
    },
    /// A dense node index referenced inside `execution_layers` exceeds `node_input_counts.len()`.
    OutOfBoundsNode {
        /// Out-of-bounds dense node ID.
        node: DenseNodeId,
        /// Total dense slot count in the plan.
        node_count: usize,
    },
}

impl fmt::Display for PlanVerificationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TopologicalViolation { source, target } => {
                write!(
                    f,
                    "topological violation: wire {source} -> {target} is not strictly forward"
                )
            }
            Self::DuplicateNode { node } => {
                write!(
                    f,
                    "duplicate node placement: dense node {node} appears more than once"
                )
            }
            Self::WriteSlotAliasing {
                layer,
                slot,
                first_node,
                second_node,
            } => write!(
                f,
                "write-slot aliasing in layer {layer}: {slot:?} written by nodes {first_node} and {second_node}"
            ),
            Self::InvalidPdcTarget {
                target_dense,
                target_port,
            } => write!(
                f,
                "invalid PDC target: dense node {target_dense} port {target_port}"
            ),
            Self::OutOfBoundsNode { node, node_count } => write!(
                f,
                "out-of-bounds node {node} in plan with {node_count} dense slots"
            ),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for PlanVerificationError {}

/// Off-RT descriptor for one node slot in a [`TopologyBuildInput`].
#[derive(Debug, Clone)]
pub struct TopologyNodeSpec {
    /// Logical UUID node identifier.
    pub id: NodeId,
    /// Dense slot index matching [`AudioThreadState::nodes`].
    pub dense_id: DenseNodeId,
    /// Port metadata for this node.
    pub definition: NodeDefinition,
    /// Intrinsic node latency in per-channel samples/frames.
    pub latency_samples: u32,
    /// Whether this node may be fused into a linear [`RenderExecutionUnit::Chain`].
    pub can_cluster: bool,
    /// Whether this node is currently bypassed.
    pub bypassed: bool,
    /// Subsystem role used for dead-branch reachability pruning.
    pub subsystem_role: NodeSubsystemRole,
}

/// Complete, self-contained off-RT snapshot used to compile a [`CompiledTopologyPlan`].
#[derive(Debug, Clone)]
pub struct TopologyBuildInput {
    /// Monotonic plan generation identifier.
    pub plan_generation: u64,
    /// Total dense slot table length (`>= max(node.dense_id) + 1`).
    pub dense_slot_count: usize,
    /// Live node descriptors in deterministic order.
    pub nodes: Vec<TopologyNodeSpec>,
    /// Explicit graph wires (forward and feedback).
    pub wires: Vec<RenderWire>,
    /// Optional explicit master output dense node ID.
    pub master_output_node: Option<DenseNodeId>,
    /// Active subsystem bitmask for reachability pruning.
    pub subsystem_mask: RenderSubsystemMask,
    /// Hardware channel count used to size pre-allocated PDC [`DelayLine`]s.
    pub hardware_channels: usize,
}

impl Default for TopologyBuildInput {
    fn default() -> Self {
        Self {
            plan_generation: 0,
            dense_slot_count: 0,
            nodes: Vec::new(),
            wires: Vec::new(),
            master_output_node: None,
            subsystem_mask: RenderSubsystemMask::LIVE_ALL,
            hardware_channels: 2,
        }
    }
}

/// Immutable, pre-verified audio topology plan compiled off the real-time thread.
#[derive(Debug)]
pub struct CompiledTopologyPlan {
    /// Monotonic plan generation counter.
    pub plan_generation: u64,
    /// Topologically ordered execution layers (units in the same layer are independent).
    pub execution_layers: Vec<Vec<RenderExecutionUnit>>,
    /// Wires with cycle-breaking back-edges marked `feedback = true`.
    pub wires: Vec<RenderWire>,
    /// Mapping from dense slot index to logical [`NodeId`].
    pub dense_to_id: Vec<Option<NodeId>>,
    /// Intrinsic per-node latencies indexed by dense node ID.
    pub node_latencies: Vec<u32>,
    /// Declared input port counts indexed by dense node ID.
    pub node_input_counts: Vec<usize>,
    /// Computed PDC delay assignments with pre-allocated off-RT [`DelayLine`]s.
    pub pdc_input_delays: Vec<PdcDelayAssignment>,
    /// Pre-computed single-producer buffer-slot allocations.
    pub buffer_slots: BufferSlotPlan,
    /// Backward reachability mask indexed by dense node ID (`true` = active).
    pub active_nodes: Vec<bool>,
    /// Master output dense node ID for this plan.
    pub master_output_node: Option<DenseNodeId>,
    /// Hardware channel count used when sizing pre-allocated delay lines.
    pub hardware_channels: usize,
    /// Pre-cloned `committed_topology_wires` snapshot (swapped in O(1) without RT allocations).
    pub(crate) staged_committed_wires: Vec<RenderWire>,
    /// Pre-sized RT-ready `input_delay_frames` table (swapped in O(1) without RT allocations).
    pub(crate) staged_input_delay_frames: Vec<Option<HashMap<usize, u32>>>,
    /// Pre-sized RT-ready `input_delays` table with pre-inserted keys (zero RT `HashMap` allocations).
    pub(crate) staged_input_delays: Vec<Option<HashMap<usize, Option<DelayLine>>>>,
    /// Pre-sized incoming-wire scratch table for zero-allocation RT PDC recalculations.
    pub(crate) staged_incoming_wires: Vec<Option<Vec<RenderWire>>>,
}

impl CompiledTopologyPlan {
    /// Verifies all structural invariants required for lock-free RT execution:
    ///
    /// 1. Every dense node appears at most once across `execution_layers` and is in bounds.
    /// 2. Every non-feedback wire's source executes strictly before its target.
    /// 3. No two distinct nodes in the same execution layer write to the same output buffer slot.
    /// 4. Every PDC delay assignment targets a valid live dense node and input port index.
    ///
    /// # Errors
    /// Returns the first [`PlanVerificationError`] encountered.
    pub fn verify(&self) -> Result<(), PlanVerificationError> {
        let node_count = self.node_input_counts.len();
        let mut locations: Vec<Option<(usize, usize, usize)>> = vec![None; node_count];

        for (layer_idx, layer) in self.execution_layers.iter().enumerate() {
            for (unit_idx, unit) in layer.iter().enumerate() {
                match unit {
                    RenderExecutionUnit::Node(dense_id) => {
                        record_node_location(
                            &mut locations,
                            *dense_id,
                            node_count,
                            (layer_idx, unit_idx, 0),
                        )?;
                    }
                    RenderExecutionUnit::Chain(chain) => {
                        for (pos, &dense_id) in chain.iter().enumerate() {
                            record_node_location(
                                &mut locations,
                                dense_id,
                                node_count,
                                (layer_idx, unit_idx, pos),
                            )?;
                        }
                    }
                }
            }
        }

        let id_to_dense = self.build_id_to_dense_map();
        for wire in &self.wires {
            if wire.feedback {
                continue;
            }
            let Some(&src_dense) = id_to_dense.get(&wire.source) else {
                continue;
            };
            let Some(&tgt_dense) = id_to_dense.get(&wire.target) else {
                continue;
            };
            let src_loc = locations.get(src_dense).copied().flatten();
            let tgt_loc = locations.get(tgt_dense).copied().flatten();
            if let (Some((sl, su, sp)), Some((tl, tu, tp))) = (src_loc, tgt_loc) {
                let strictly_before = sl < tl || (sl == tl && su == tu && sp < tp);
                if !strictly_before {
                    return Err(PlanVerificationError::TopologicalViolation {
                        source: src_dense,
                        target: tgt_dense,
                    });
                }
            } else if src_loc.is_some() || tgt_loc.is_some() {
                return Err(PlanVerificationError::TopologicalViolation {
                    source: src_dense,
                    target: tgt_dense,
                });
            }
        }

        self.verify_single_producer_slots()?;
        self.verify_pdc_targets()?;
        Ok(())
    }

    fn build_id_to_dense_map(&self) -> HashMap<NodeId, DenseNodeId> {
        let mut map = HashMap::with_capacity(self.dense_to_id.len());
        for (dense_id, id_opt) in self.dense_to_id.iter().enumerate() {
            if let Some(id) = id_opt {
                map.insert(*id, dense_id);
            }
        }
        map
    }

    fn verify_single_producer_slots(&self) -> Result<(), PlanVerificationError> {
        let mut seen_writers: HashMap<(u8, usize), DenseNodeId> = HashMap::new();
        for (layer_idx, layer) in self.execution_layers.iter().enumerate() {
            seen_writers.clear();
            for unit in layer {
                match unit {
                    RenderExecutionUnit::Node(dense_id) => {
                        self.check_node_write_slots(layer_idx, *dense_id, &mut seen_writers)?;
                    }
                    RenderExecutionUnit::Chain(chain) => {
                        for &dense_id in chain {
                            self.check_node_write_slots(layer_idx, dense_id, &mut seen_writers)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn check_node_write_slots(
        &self,
        layer_idx: usize,
        dense_id: DenseNodeId,
        seen_writers: &mut HashMap<(u8, usize), DenseNodeId>,
    ) -> Result<(), PlanVerificationError> {
        let Some(Some(alloc)) = self.buffer_slots.node_allocations.get(dense_id) else {
            return Ok(());
        };
        for &out_ref in &alloc.outputs {
            let slot_key = match out_ref {
                BufferRef::Audio(idx) => Some((SLOT_KIND_AUDIO, idx)),
                BufferRef::Midi(idx) => Some((SLOT_KIND_MIDI, idx)),
                BufferRef::Control(idx) => Some((SLOT_KIND_CONTROL, idx)),
                BufferRef::Feedback(_) | BufferRef::Empty => None,
            };
            if let Some(key) = slot_key {
                if let Some(&first_node) = seen_writers.get(&key) {
                    if first_node != dense_id {
                        return Err(PlanVerificationError::WriteSlotAliasing {
                            layer: layer_idx,
                            slot: out_ref,
                            first_node,
                            second_node: dense_id,
                        });
                    }
                } else {
                    seen_writers.insert(key, dense_id);
                }
            }
        }
        Ok(())
    }

    fn verify_pdc_targets(&self) -> Result<(), PlanVerificationError> {
        for assignment in &self.pdc_input_delays {
            let valid_dense = assignment.target_dense < self.node_input_counts.len()
                && self
                    .dense_to_id
                    .get(assignment.target_dense)
                    .is_some_and(Option::is_some);
            let valid_port = valid_dense
                && assignment.target_port < self.node_input_counts[assignment.target_dense];
            if !valid_port {
                return Err(PlanVerificationError::InvalidPdcTarget {
                    target_dense: assignment.target_dense,
                    target_port: assignment.target_port,
                });
            }
        }
        Ok(())
    }
}

fn record_node_location(
    locations: &mut [Option<(usize, usize, usize)>],
    dense_id: DenseNodeId,
    node_count: usize,
    loc: (usize, usize, usize),
) -> Result<(), PlanVerificationError> {
    let Some(slot) = locations.get_mut(dense_id) else {
        return Err(PlanVerificationError::OutOfBoundsNode {
            node: dense_id,
            node_count,
        });
    };
    if slot.is_some() {
        return Err(PlanVerificationError::DuplicateNode { node: dense_id });
    }
    *slot = Some(loc);
    Ok(())
}

impl AudioThreadState {
    /// Captures an off-RT [`TopologyBuildInput`] snapshot of the current graph state.
    #[must_use]
    pub fn snapshot_topology_build_input(&self, plan_generation: u64) -> TopologyBuildInput {
        let mut nodes = Vec::with_capacity(self.nodes.len());
        for (dense_id, node_opt) in self.nodes.iter().enumerate() {
            let Some(node) = node_opt.as_ref() else {
                continue;
            };
            let Some(&id) = self.dense_to_id.get(dense_id) else {
                continue;
            };
            let def = self
                .node_definitions
                .get(dense_id)
                .and_then(Option::as_ref)
                .cloned()
                .unwrap_or_else(|| node.definition());
            nodes.push(TopologyNodeSpec {
                id,
                dense_id,
                definition: def,
                latency_samples: node.latency_samples(),
                can_cluster: node.can_cluster(),
                bypassed: node.is_bypassed(),
                subsystem_role: node.subsystem_role(),
            });
        }

        TopologyBuildInput {
            plan_generation,
            dense_slot_count: self.nodes.len(),
            nodes,
            wires: self.topology_wires.clone(),
            master_output_node: self.master_output_node,
            subsystem_mask: self.subsystem_mask,
            hardware_channels: self.hardware_channels.max(1),
        }
    }

    /// Returns the generation counter of the most recently applied [`CompiledTopologyPlan`].
    #[inline]
    #[must_use]
    pub const fn current_plan_generation(&self) -> u64 {
        self.plan_generation
    }

    /// Swaps a pre-compiled, verified [`CompiledTopologyPlan`] into `self` at a block boundary.
    ///
    /// Performs zero heap allocations and zero heap deallocations on the real-time audio thread
    /// when pre-sized buffer capacities suffice; all displaced plan structures and obsolete
    /// [`DelayLine`]s are retired into `plan_gc_queue` and `delay_gc_queue`.
    pub fn apply_compiled_plan(&mut self, mut plan: Box<CompiledTopologyPlan>) {
        self.recycle_and_clear_buffers();

        let hw_channels = self.hardware_channels.max(1);
        let audio_count = plan.buffer_slots.audio_buffer_count;
        let midi_count = plan.buffer_slots.midi_buffer_count;
        let control_count = plan.buffer_slots.control_buffer_count;

        core::mem::swap(
            &mut self.topology_execution_order,
            &mut plan.execution_layers,
        );
        core::mem::swap(&mut self.topology_wires, &mut plan.wires);
        core::mem::swap(
            &mut self.committed_topology_wires,
            &mut plan.staged_committed_wires,
        );
        self.clear_topology_crossfade_state();
        core::mem::swap(
            &mut self.node_allocations,
            &mut plan.buffer_slots.node_allocations,
        );
        core::mem::swap(
            &mut self.feedback_buffer_indices,
            &mut plan.buffer_slots.feedback_buffer_indices,
        );
        core::mem::swap(&mut self.latency_samples_cached, &mut plan.node_latencies);

        let new_active = core::mem::take(&mut plan.active_nodes);
        if let Some(old_active) = self.active_nodes.replace(new_active) {
            plan.active_nodes = old_active;
        }

        for assignment in plan.pdc_input_delays.drain(..) {
            let needed_samples = (assignment.delay_samples as usize).saturating_mul(hw_channels);
            let existing_line = self
                .input_delays
                .get_mut(assignment.target_dense)
                .and_then(Option::as_mut)
                .and_then(|map| map.get_mut(&assignment.target_port))
                .and_then(Option::take);

            let chosen_line = match existing_line {
                Some(mut live) if live.capacity() >= needed_samples => {
                    live.set_delay_crossfaded(needed_samples as f32);
                    crate::engine::commands::push_to_gc_queue(
                        self.delay_gc_queue.as_ref(),
                        &mut self.deferred_drop_producer,
                        self.deferred_drop_consumer.as_mut(),
                        assignment.delay_line,
                    );
                    live
                }
                Some(too_small) => {
                    crate::engine::commands::push_to_gc_queue(
                        self.delay_gc_queue.as_ref(),
                        &mut self.deferred_drop_producer,
                        self.deferred_drop_consumer.as_mut(),
                        too_small,
                    );
                    assignment.delay_line
                }
                None => assignment.delay_line,
            };

            if let Some(Some(staged_map)) =
                plan.staged_input_delays.get_mut(assignment.target_dense)
                && let Some(slot) = staged_map.get_mut(&assignment.target_port)
            {
                *slot = Some(chosen_line);
            } else {
                crate::engine::commands::push_to_gc_queue(
                    self.delay_gc_queue.as_ref(),
                    &mut self.deferred_drop_producer,
                    self.deferred_drop_consumer.as_mut(),
                    chosen_line,
                );
            }
        }

        core::mem::swap(
            &mut self.input_delay_frames,
            &mut plan.staged_input_delay_frames,
        );
        core::mem::swap(&mut self.input_delays, &mut plan.staged_input_delays);
        core::mem::swap(
            &mut self.incoming_wires_scratch,
            &mut plan.staged_incoming_wires,
        );

        for delay_map in plan.staged_input_delays.iter_mut().flatten() {
            for delay_opt in delay_map.values_mut() {
                if let Some(old_delay) = delay_opt.take() {
                    crate::engine::commands::push_to_gc_queue(
                        self.delay_gc_queue.as_ref(),
                        &mut self.deferred_drop_producer,
                        self.deferred_drop_consumer.as_mut(),
                        old_delay,
                    );
                }
            }
        }

        self.master_output_node = plan.master_output_node;
        self.committed_master_output_node = self.master_output_node;
        self.plan_generation = plan.plan_generation;
        self.topology_rebuild_count = self.topology_rebuild_count.saturating_add(1);
        self.pending_rebuild = false;

        self.buffers.resize_with(audio_count, || None);
        self.midi_buffers.resize_with(midi_count, || None);
        self.control_vars.resize_with(control_count, || None);
        self.buffer_ref_counts.resize(audio_count, 0);
        let node_len = self.nodes.len();
        self.node_silent_samples.resize(node_len, 0);
        self.node_bypass_fades.resize(node_len, 0.0);
        self.faulty_nodes.resize(node_len, false);

        if !self.feedback_buffer_indices.is_empty() {
            let frames = self.last_process_frames.max(crate::buffer_pool::MAX_FRAMES);
            self.preallocate_feedback_storage(frames);
        }

        #[cfg(feature = "std")]
        if !crate::safety::is_in_real_time_context() {
            self.preallocate_parallel_scratch();
        }

        self.video_sink_index_valid = false;
        crate::engine::commands::push_to_gc_queue(
            self.plan_gc_queue.as_ref(),
            &mut self.deferred_drop_producer,
            self.deferred_drop_consumer.as_mut(),
            plan,
        );
    }
}
