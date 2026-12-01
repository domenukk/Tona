//! Off-RT [`BackgroundPlanBuilder`] topology sync for `tona_studio_native` (`ML.106b`).

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
};

use audio_engine::{
    AudioCommand, BackgroundPlanBuilder, CompiledTopologyPlan, DenseNodeId, GraphNode,
    NodeDefinition, NodeId, NodeSubsystemRole, PlanBuilderError, RealtimeAudioDriver,
    RenderSubsystemMask, TopologyBuildInput, TopologyNodeSpec, commands::RenderWire,
    compile_topology_plan, persistence::SerializedWire, realtime::DEFAULT_STEREO_CHANNELS,
};
use tracing::{debug, warn};

#[derive(Debug, Clone)]
pub(super) struct TrackedNodeMeta {
    id: NodeId,
    pub(super) definition: NodeDefinition,
    latency: u32,
    can_cluster: bool,
    bypassed: bool,
    role: NodeSubsystemRole,
}

impl TrackedNodeMeta {
    #[must_use]
    pub(super) fn from_node(id: NodeId, n: &dyn GraphNode) -> Self {
        let (definition, latency) = (n.definition(), n.latency_samples());
        let (can_cluster, bypassed, role) = (n.can_cluster(), n.is_bypassed(), n.subsystem_role());
        Self {
            id,
            definition,
            latency,
            can_cluster,
            bypassed,
            role,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct GraphTopologySnapshot(pub(super) TopologyBuildInput);

#[derive(Debug)]
pub(super) struct NativePlanSync {
    builder: Option<BackgroundPlanBuilder>,
    dense_slots: Vec<Option<TrackedNodeMeta>>,
    id_to_dense: HashMap<NodeId, DenseNodeId>,
    next_generation: u64,
    applied_plan_count: u64,
    untracked_spawn: bool,
}

impl NativePlanSync {
    #[must_use]
    pub(super) fn new() -> Self {
        let builder = match BackgroundPlanBuilder::new() {
            Ok(bg) => Some(bg),
            Err(e) => {
                warn!("BackgroundPlanBuilder unavailable ({e}); using fallback");
                None
            }
        };
        Self::from_builder(builder)
    }

    #[must_use]
    pub(super) fn from_builder(builder: Option<BackgroundPlanBuilder>) -> Self {
        let (dense_slots, id_to_dense) = (Vec::new(), HashMap::new());
        Self {
            builder,
            dense_slots,
            id_to_dense,
            next_generation: 0,
            applied_plan_count: 0,
            untracked_spawn: false,
        }
    }

    pub(super) fn reset_for_fresh_driver(&mut self) {
        self.dense_slots.clear();
        self.id_to_dense.clear();
        self.untracked_spawn = false;
    }

    pub(super) const fn mark_untracked_external_spawn(&mut self) {
        self.untracked_spawn = true;
    }

    /// Mirrors `AudioThreadState::handle_spawn_node` slot allocation (`existing -> None -> push`).
    pub(super) fn record_spawn(&mut self, meta: TrackedNodeMeta) -> DenseNodeId {
        let id = meta.id;
        let dense_id = if let Some(&d) = self
            .id_to_dense
            .get(&id)
            .filter(|&&d| d < self.dense_slots.len())
        {
            self.dense_slots[d] = Some(meta);
            d
        } else if let Some(free_idx) = self.dense_slots.iter().position(Option::is_none) {
            self.dense_slots[free_idx] = Some(meta);
            free_idx
        } else {
            self.dense_slots.push(Some(meta));
            self.dense_slots.len() - 1
        };
        self.id_to_dense.insert(id, dense_id);
        dense_id
    }

    pub(super) fn record_despawn(&mut self, id: NodeId) {
        if let Some(slot) = self
            .id_to_dense
            .remove(&id)
            .and_then(|d| self.dense_slots.get_mut(d))
        {
            *slot = None;
        }
    }

    pub(super) fn record_bypass(&mut self, id: NodeId, bypassed: bool) {
        if let Some(&d) = self.id_to_dense.get(&id)
            && let Some(Some(meta)) = self.dense_slots.get_mut(d)
        {
            meta.bypassed = bypassed;
        }
    }

    /// Extracts a [`GraphTopologySnapshot`] for the staged graph and `serialized_wires`.
    pub(super) fn extract_snapshot(
        &mut self,
        serialized_wires: &[SerializedWire],
        master_node: Option<NodeId>,
        non_clusterable: &[NodeId],
    ) -> Result<GraphTopologySnapshot, String> {
        let mut wires = Vec::with_capacity(serialized_wires.len());
        let mut seen_in = HashSet::with_capacity(serialized_wires.len());
        for sw in serialized_wires {
            let (src, tgt) = (self.meta(sw.source_node)?, self.meta(sw.target_node)?);
            let source_port = resolve_out_port(&src.definition, &sw.source_port)
                .ok_or_else(|| format!("missing out port '{}'", sw.source_port))?;
            let target_port = tgt
                .definition
                .inputs
                .iter()
                .position(|p| p.name == sw.target_port);
            let target_port = target_port.ok_or("missing input port")?;
            if !seen_in.insert((sw.target_node, target_port)) {
                return Err(format!("fan-in collision on port {target_port}"));
            }
            wires.push(RenderWire {
                source: sw.source_node,
                source_port,
                target: sw.target_node,
                target_port,
                feedback: false,
            });
        }
        let master_output_node = master_node
            .map(|mid| {
                self.id_to_dense
                    .get(&mid)
                    .copied()
                    .ok_or("untracked master")
            })
            .transpose()?;
        let specs = self.dense_slots.iter().enumerate();
        let nodes = specs
            .filter_map(|(dense_id, slot)| {
                let m = slot.as_ref()?;
                let can_cluster = m.can_cluster && !non_clusterable.contains(&m.id);
                Some(TopologyNodeSpec {
                    id: m.id,
                    dense_id,
                    definition: m.definition.clone(),
                    latency_samples: m.latency,
                    can_cluster,
                    bypassed: m.bypassed,
                    subsystem_role: m.role,
                })
            })
            .collect();
        self.next_generation = self.next_generation.saturating_add(1);
        Ok(GraphTopologySnapshot(TopologyBuildInput {
            plan_generation: self.next_generation,
            dense_slot_count: self.dense_slots.len(),
            nodes,
            wires,
            master_output_node,
            subsystem_mask: RenderSubsystemMask::LIVE_ALL,
            hardware_channels: DEFAULT_STEREO_CHANNELS,
        }))
    }

    /// Compiles `snapshot` off-RT via [`BackgroundPlanBuilder`] (with synchronous fallback).
    pub(super) fn compile_plan(
        &mut self,
        snap: GraphTopologySnapshot,
    ) -> Result<Box<CompiledTopologyPlan>, String> {
        if let Some(ref mut builder) = self.builder {
            match builder.rebuild_sync(snap.0.clone()) {
                Ok(_gen) => {
                    if let Some(plan) = builder.try_take_latest_plan() {
                        return Ok(plan);
                    }
                    warn!("BackgroundPlanBuilder slot was empty; compiling inline");
                }
                Err(PlanBuilderError::Verification(err)) => return Err(err.to_string()),
                Err(err) => {
                    warn!("BackgroundPlanBuilder stopped ({err}); switching to fallback");
                    self.builder = None;
                }
            }
        }
        compile_topology_plan(&snap.0)
            .map(Box::new)
            .map_err(|e| e.to_string())
    }

    pub(super) fn compile_and_apply(
        &mut self,
        audio_driver: &RealtimeAudioDriver,
        wires: &[SerializedWire],
        master_node: Option<NodeId>,
        non_clusterable: &[NodeId],
    ) -> bool {
        if self.untracked_spawn {
            return false;
        }
        let plan = match self
            .extract_snapshot(wires, master_node, non_clusterable)
            .and_then(|snap| self.compile_plan(snap))
        {
            Ok(plan) => plan,
            Err(err) => {
                debug!("Off-RT plan falling back to UpdateTopology: {err}");
                return false;
            }
        };
        if let Err(err) = audio_driver.send_graph_command(AudioCommand::ApplyCompiledPlan(plan)) {
            warn!("Failed to dispatch ApplyCompiledPlan: {err}");
            return false;
        }
        self.applied_plan_count = self.applied_plan_count.saturating_add(1);
        true
    }

    pub(super) fn shutdown(&mut self) {
        self.builder = None;
    }

    #[cfg(test)]
    #[must_use]
    pub(super) fn stats(&self) -> (u64, u64) {
        let bg = self
            .builder
            .as_ref()
            .map_or(0, BackgroundPlanBuilder::compile_count);
        (bg, self.applied_plan_count)
    }

    fn meta(&self, id: NodeId) -> Result<&TrackedNodeMeta, &'static str> {
        let d = self.id_to_dense.get(&id).copied().ok_or("untracked node")?;
        let slot = self.dense_slots.get(d).and_then(Option::as_ref);
        slot.ok_or("empty slot")
    }
}

impl Drop for NativePlanSync {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn resolve_out_port(def: &NodeDefinition, name: &str) -> Option<usize> {
    if let Some(i) = def.outputs.iter().position(|p| p.name == name) {
        return Some(i);
    }
    let fb = match def.name.as_str() {
        "Mixer" | "master_bus" if name.starts_with("out") => "out",
        "Sequencer" if name == "midi_out" => "midi_out_0",
        _ => return None,
    };
    def.outputs.iter().position(|p| p.name == fb)
}

thread_local! {
    static PLAN_SYNC: RefCell<Option<NativePlanSync>> = const { RefCell::new(None) };
}

pub(super) fn with_thread_plan_sync<R>(f: impl FnOnce(&mut NativePlanSync) -> R) -> R {
    PLAN_SYNC.with(|c| f(c.borrow_mut().get_or_insert_with(NativePlanSync::new)))
}

pub(super) fn shutdown_thread_plan_sync() {
    PLAN_SYNC.with(|c| c.borrow_mut().take().map_or((), |mut s| s.shutdown()));
}
