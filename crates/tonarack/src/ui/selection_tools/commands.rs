//! Atomic undoable commands for multi-node move, batch remove, cable-preserving replace, and grouping.

use std::collections::{HashMap, HashSet};

use audio_engine::graph::{DataType, PortDefinition};
use bevy::{ecs::world::CommandQueue, prelude::*};
use uuid::Uuid;

use crate::{
    audio::graph::{AudioGraph, NodeDefinitionComponent, NodeId, Wire},
    core::{
        module::ModuleRegistry,
        state::{NodeData, NodeGroupDef, TonaRackState},
    },
    ui::{
        context_menu::{ContextMenuState, MenuContext},
        editor::{GraphEditorWorld, GraphWorldEntity},
        physics::NodePhysics,
        ui_actions::{DynamicNodeParams, SpawnNodeOptions, SpawnNodeParams, spawn_node_core},
        undo::{
            UndoCommand, UndoStack, despawn_node_and_prune_wires, find_entity_by_node_id,
            spawn_connection_from_world,
        },
        widgets::{Selected, node::NodeViewport},
    },
};

const GROUP_ACCENT_COUNT: u8 = 4;
const FALLBACK_MODAL_CENTER: Vec2 = Vec2::new(500.0, 320.0);

fn resolve_graph_world_parent(world: &mut World, hint: Option<Entity>) -> Option<Entity> {
    hint.filter(|&e| world.entities().contains(e))
        .or_else(|| {
            world
                .get_resource::<GraphWorldEntity>()
                .map(|r| r.0)
                .filter(|&e| world.entities().contains(e))
        })
        .or_else(|| {
            let mut q = world.query_filtered::<Entity, With<GraphEditorWorld>>();
            q.iter(world).next()
        })
}

fn apply_node_position(world: &mut World, node_id: NodeId, pos: Vec2) {
    if let Some(mut state) = world.get_resource_mut::<TonaRackState>()
        && let Some(nd) = state.nodes.get_mut(&node_id.0)
    {
        nd.position = pos;
    }
    if let Some(ent) = find_entity_by_node_id(world, node_id) {
        if let Some(mut phys) = world.get_mut::<NodePhysics>(ent) {
            phys.current_position = pos;
            phys.target_position = pos;
            phys.velocity = Vec2::ZERO;
        }
        if let Some(mut node) = world.get_mut::<Node>(ent) {
            node.left = Val::Px(pos.x);
            node.top = Val::Px(pos.y);
        }
    }
}

#[derive(Debug, Clone)]
struct CapturedNodeSnapshot {
    node_id: NodeId,
    module_name: String,
    custom_name: Option<String>,
    is_collapsed: bool,
    position: Vec2,
    group_id: Option<Uuid>,
    json: String,
    input_types: HashMap<String, Vec<DataType>>,
    output_types: HashMap<String, Vec<DataType>>,
}

type NodePortTypeMaps = (
    HashMap<String, Vec<DataType>>,
    HashMap<String, Vec<DataType>>,
);

fn capture_node_snapshots(world: &mut World, targets: &[NodeId]) -> Vec<CapturedNodeSnapshot> {
    let mut def_map: HashMap<NodeId, NodePortTypeMaps> = HashMap::new();
    {
        let mut q = world.query::<(&NodeId, &NodeDefinitionComponent)>();
        for (nid, def) in q.iter(world) {
            if targets.contains(nid) {
                let ins = def
                    .0
                    .inputs
                    .iter()
                    .map(|p| {
                        let tys = if p.data_types.is_empty() {
                            vec![DataType::Audio]
                        } else {
                            p.data_types.clone()
                        };
                        (p.name.clone(), tys)
                    })
                    .collect();
                let outs = def
                    .0
                    .outputs
                    .iter()
                    .map(|p| {
                        let tys = if p.data_types.is_empty() {
                            vec![DataType::Audio]
                        } else {
                            p.data_types.clone()
                        };
                        (p.name.clone(), tys)
                    })
                    .collect();
                def_map.insert(*nid, (ins, outs));
            }
        }
    }

    let Some(state) = world.get_resource::<TonaRackState>() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(targets.len());
    for &nid in targets {
        let Some(nd) = state.nodes.get(&nid.0) else {
            continue;
        };
        let json = match serde_json::to_string(nd) {
            Ok(s) => s,
            Err(err) => {
                error!("Failed to serialize node {nid:?} for batch undo: {err}");
                continue;
            }
        };
        let (input_types, output_types) = def_map
            .remove(&nid)
            .unwrap_or_else(|| (HashMap::new(), HashMap::new()));
        let is_collapsed = nd
            .metadata
            .get::<crate::core::metadata::IsCollapsed>()
            .is_some_and(|c| c.0);
        out.push(CapturedNodeSnapshot {
            node_id: nid,
            module_name: nd.state.module_name().to_string(),
            custom_name: nd.name.clone(),
            is_collapsed,
            position: nd.position,
            group_id: nd.group_id,
            json,
            input_types,
            output_types,
        });
    }
    out
}

fn restore_node_snapshots(
    world: &mut World,
    snapshots: &[CapturedNodeSnapshot],
    wires: &[Wire],
    groups: &[NodeGroupDef],
    parent: Option<Entity>,
    select_restored: bool,
) {
    let resolved_parent = resolve_graph_world_parent(world, parent);
    if !groups.is_empty()
        && let Some(mut st) = world.get_resource_mut::<TonaRackState>()
    {
        for g in groups {
            st.groups.insert(g.id, g.clone());
        }
    }

    world.resource_scope(|world, registry: Mut<ModuleRegistry>| {
        world.resource_scope(|world, mut state: Mut<TonaRackState>| {
            world.resource_scope(|world, asset_server: Mut<AssetServer>| {
                let mut queue = CommandQueue::default();
                let mut commands = Commands::new(&mut queue, world);
                for snap in snapshots {
                    match NodeData::from_json_with_registry(&snap.json, &registry) {
                        Ok(data) => {
                            state.nodes.insert(snap.node_id.0, data);
                            if let Some(data_ref) = state.nodes.get(&snap.node_id.0) {
                                spawn_node_core(
                                    &mut commands,
                                    &asset_server,
                                    SpawnNodeParams::<std::collections::hash_map::RandomState> {
                                        registry: &registry,
                                        name: &snap.module_name,
                                        display_name: None,
                                        pos: data_ref.position,
                                        node_id: snap.node_id,
                                        parent: resolved_parent,
                                        initial_settings: None,
                                        node_data: Some(data_ref),
                                    },
                                );
                            }
                        }
                        Err(err) => error!("Failed to restore node {:?}: {err}", snap.node_id),
                    }
                }
                queue.apply(world);
            });
        });
    });

    if select_restored {
        for snap in snapshots {
            if let Some(ent) = find_entity_by_node_id(world, snap.node_id) {
                world.entity_mut(ent).insert(Selected);
            }
        }
    }

    for w in wires {
        spawn_connection_from_world(
            world,
            w.source_node,
            w.source_pin.clone(),
            w.target_node,
            w.target_pin.clone(),
        );
    }
}

fn capture_incident_wires(world: &World, node_set: &HashSet<NodeId>) -> Vec<Wire> {
    let Some(graph) = world.get_resource::<AudioGraph>() else {
        return Vec::new();
    };
    graph
        .wires
        .iter()
        .filter(|w| node_set.contains(&w.source_node) || node_set.contains(&w.target_node))
        .cloned()
        .collect()
}

/// Atomic undo command for rigid multi-node and group drags (`(NodeId, old_pos, new_pos)`).
#[derive(Debug, Clone)]
pub struct BatchMoveNodesCommand {
    pub moves: Vec<(NodeId, Vec2, Vec2)>,
}

impl BatchMoveNodesCommand {
    #[must_use]
    pub fn new(moves: Vec<(NodeId, Vec2, Vec2)>) -> Box<Self> {
        Box::new(Self { moves })
    }
}

impl UndoCommand for BatchMoveNodesCommand {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn execute(&mut self, world: &mut World) {
        for &(nid, _, to) in &self.moves {
            apply_node_position(world, nid, to);
        }
    }
    fn undo(&mut self, world: &mut World) {
        for &(nid, from, _) in &self.moves {
            apply_node_position(world, nid, from);
        }
    }
    fn description(&self) -> String {
        format!("Move {} Node(s)", self.moves.len())
    }
}

/// Atomic undo command removing one or more selected nodes together with all incident wires.
#[derive(Debug)]
pub struct BatchRemoveNodesCommand {
    targets: Vec<NodeId>,
    snapshots: Vec<CapturedNodeSnapshot>,
    wires: Vec<Wire>,
    pruned_groups: Vec<NodeGroupDef>,
    parent: Option<Entity>,
    captured: bool,
}

impl BatchRemoveNodesCommand {
    #[must_use]
    pub fn new(targets: Vec<NodeId>, parent: Option<Entity>) -> Box<Self> {
        Box::new(Self {
            targets,
            snapshots: Vec::new(),
            wires: Vec::new(),
            pruned_groups: Vec::new(),
            parent,
            captured: false,
        })
    }
}

impl UndoCommand for BatchRemoveNodesCommand {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn execute(&mut self, world: &mut World) {
        let target_set: HashSet<NodeId> = self.targets.iter().copied().collect();
        if !self.captured {
            self.snapshots = capture_node_snapshots(world, &self.targets);
            self.wires = capture_incident_wires(world, &target_set);
            self.captured = true;
        }
        for &nid in &self.targets {
            despawn_node_and_prune_wires(world, nid);
        }
        if let Some(mut st) = world.get_resource_mut::<TonaRackState>() {
            let live_groups: HashSet<Uuid> = st.nodes.values().filter_map(|n| n.group_id).collect();
            let dead: Vec<Uuid> = st
                .groups
                .keys()
                .copied()
                .filter(|gid| !live_groups.contains(gid))
                .collect();
            self.pruned_groups.clear();
            for gid in dead {
                if let Some(def) = st.groups.remove(&gid) {
                    self.pruned_groups.push(def);
                }
            }
        }
    }
    fn undo(&mut self, world: &mut World) {
        restore_node_snapshots(
            world,
            &self.snapshots,
            &self.wires,
            &self.pruned_groups,
            self.parent,
            true,
        );
    }
    fn description(&self) -> String {
        format!("Remove {} Node(s)", self.targets.len())
    }
}

fn is_primary_signal_alias(pin: &str, is_input: bool) -> bool {
    if is_input {
        matches!(
            pin,
            "in" | "input" | "in_signal" | "in0" | "in_l" | "audio_in" | "midi_in"
        )
    } else {
        matches!(
            pin,
            "out" | "output" | "out0" | "out_l" | "audio_out" | "midi_out"
        )
    }
}

/// Finds the best compatible port name on `new_ports` for rewiring `old_pin` (`old_type`).
#[must_use]
pub fn match_replacement_port<S: std::hash::BuildHasher>(
    old_pin: &str,
    old_type: DataType,
    is_input: bool,
    new_ports: &[PortDefinition],
    used_ports: &HashSet<String, S>,
) -> Option<String> {
    match_replacement_port_any(old_pin, &[old_type], is_input, new_ports, used_ports)
}

fn match_replacement_port_any<S: std::hash::BuildHasher>(
    old_pin: &str,
    old_types: &[DataType],
    is_input: bool,
    new_ports: &[PortDefinition],
    used_ports: &HashSet<String, S>,
) -> Option<String> {
    let type_ok = |p: &PortDefinition| -> bool {
        let p_types = if p.data_types.is_empty() {
            &[DataType::Audio][..]
        } else {
            p.data_types.as_slice()
        };
        old_types.iter().any(|old_ty| {
            p_types.iter().any(|p_ty| {
                if is_input {
                    old_ty.is_compatible_with(p_ty)
                } else {
                    p_ty.is_compatible_with(old_ty)
                }
            })
        })
    };
    let exact_type_ok = |p: &PortDefinition| -> bool {
        old_types.iter().any(|old_ty| p.data_types.contains(old_ty))
    };

    // 1. Exact pin name with compatible signal type.
    if let Some(p) = new_ports
        .iter()
        .find(|p| p.name == old_pin && !used_ports.contains(&p.name) && type_ok(p))
    {
        return Some(p.name.clone());
    }
    // 2. Canonical primary signal alias (`in` <-> `in_signal` <-> `input` <-> `in0`, `out` <-> `out0`).
    if is_primary_signal_alias(old_pin, is_input)
        && let Some(p) = new_ports.iter().find(|p| {
            is_primary_signal_alias(&p.name, is_input)
                && !used_ports.contains(&p.name)
                && type_ok(p)
        })
    {
        return Some(p.name.clone());
    }
    // 3. First unused port with exact matching DataType (preferring mandatory signal ports).
    if let Some(p) = new_ports
        .iter()
        .find(|p| !used_ports.contains(&p.name) && exact_type_ok(p) && p.required.is_mandatory())
    {
        return Some(p.name.clone());
    }
    if let Some(p) = new_ports
        .iter()
        .find(|p| !used_ports.contains(&p.name) && exact_type_ok(p))
    {
        return Some(p.name.clone());
    }
    // 4. First unused port with any compatible DataType.
    new_ports
        .iter()
        .find(|p| !used_ports.contains(&p.name) && type_ok(p))
        .map(|p| p.name.clone())
}

/// Atomic undo command replacing selected nodes with `target_module` while preserving compatible wires.
#[derive(Debug)]
pub struct BatchReplaceNodesCommand {
    targets: Vec<NodeId>,
    replacement_ids: Vec<NodeId>,
    target_module: String,
    snapshots: Vec<CapturedNodeSnapshot>,
    original_wires: Vec<Wire>,
    parent: Option<Entity>,
    captured: bool,
}

impl BatchReplaceNodesCommand {
    #[must_use]
    pub fn new(targets: Vec<NodeId>, target_module: String, parent: Option<Entity>) -> Box<Self> {
        let replacement_ids = targets.iter().map(|_| NodeId::new()).collect();
        Box::new(Self {
            targets,
            replacement_ids,
            target_module,
            snapshots: Vec::new(),
            original_wires: Vec::new(),
            parent,
            captured: false,
        })
    }
}

impl UndoCommand for BatchReplaceNodesCommand {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn execute(&mut self, world: &mut World) {
        let target_set: HashSet<NodeId> = self.targets.iter().copied().collect();
        if !self.captured {
            self.snapshots = capture_node_snapshots(world, &self.targets);
            self.original_wires = capture_incident_wires(world, &target_set);
            self.captured = true;
        }
        if self.snapshots.is_empty() {
            return;
        }
        let parent = resolve_graph_world_parent(world, self.parent);
        self.parent = parent;

        let new_def_opt = world.resource_scope(|_, registry: Mut<ModuleRegistry>| {
            registry
                .get(&self.target_module)
                .map(|m| m.spawn_audio_node().definition())
        });
        let Some(new_def) = new_def_opt else {
            warn!(
                "Cannot replace nodes: unknown target module '{}'",
                self.target_module
            );
            return;
        };

        for snap in &self.snapshots {
            despawn_node_and_prune_wires(world, snap.node_id);
        }

        let mut id_map: HashMap<NodeId, NodeId> = HashMap::with_capacity(self.snapshots.len());
        let mut snap_map: HashMap<NodeId, &CapturedNodeSnapshot> =
            HashMap::with_capacity(self.snapshots.len());

        world.resource_scope(|world, registry: Mut<ModuleRegistry>| {
            world.resource_scope(|world, mut state: Mut<TonaRackState>| {
                world.resource_scope(|world, asset_server: Mut<AssetServer>| {
                    let mut queue = CommandQueue::default();
                    let mut commands = Commands::new(&mut queue, world);
                    for (idx, snap) in self.snapshots.iter().enumerate() {
                        let new_id = self.replacement_ids[idx];
                        id_map.insert(snap.node_id, new_id);
                        snap_map.insert(snap.node_id, snap);
                        crate::ui::ui_actions::spawn_node_dynamic(
                            &mut commands,
                            &asset_server,
                            &registry,
                            &mut state,
                            DynamicNodeParams {
                                name: &self.target_module,
                                pos: snap.position,
                                options: SpawnNodeOptions {
                                    parent,
                                    id_override: Some(new_id),
                                    initial_settings: None,
                                    name_override: snap.custom_name.clone(),
                                },
                            },
                        );
                        if let Some(nd) = state.nodes.get_mut(&new_id.0) {
                            if let Some(gid) = snap.group_id {
                                nd.group_id = Some(gid);
                            }
                            if snap.is_collapsed {
                                nd.metadata.insert(crate::core::metadata::IsCollapsed(true));
                            }
                        }
                    }
                    queue.apply(world);
                });
            });
        });

        for (idx, snap) in self.snapshots.iter().enumerate() {
            let new_id = self.replacement_ids[idx];
            if let Some(ent) = find_entity_by_node_id(world, new_id) {
                let mut e_mut = world.entity_mut(ent);
                e_mut.insert(Selected);
                if snap.is_collapsed {
                    e_mut.insert(crate::ui::widgets::node::NodeCollapsed);
                }
            }
        }

        let mut used_in: HashMap<NodeId, HashSet<String>> = HashMap::new();
        let mut used_out: HashMap<NodeId, HashSet<String>> = HashMap::new();
        let default_types = [DataType::Audio];
        for w in &self.original_wires {
            let (final_src, final_src_pin, mapped_out) =
                if let Some(&new_src) = id_map.get(&w.source_node) {
                    let old_tys = snap_map
                        .get(&w.source_node)
                        .and_then(|s| s.output_types.get(&w.source_pin))
                        .map_or(&default_types[..], Vec::as_slice);
                    let empty = HashSet::new();
                    let used = used_out.get(&new_src).unwrap_or(&empty);
                    let Some(mapped) = match_replacement_port_any(
                        &w.source_pin,
                        old_tys,
                        false,
                        &new_def.outputs,
                        used,
                    ) else {
                        continue;
                    };
                    (new_src, mapped.clone(), Some((new_src, mapped)))
                } else {
                    (w.source_node, w.source_pin.clone(), None)
                };

            let (final_dst, final_dst_pin, mapped_in) = if let Some(&new_dst) =
                id_map.get(&w.target_node)
            {
                let old_tys = snap_map
                    .get(&w.target_node)
                    .and_then(|s| s.input_types.get(&w.target_pin))
                    .map_or(&default_types[..], Vec::as_slice);
                let empty = HashSet::new();
                let used = used_in.get(&new_dst).unwrap_or(&empty);
                let Some(mapped) =
                    match_replacement_port_any(&w.target_pin, old_tys, true, &new_def.inputs, used)
                else {
                    continue;
                };
                (new_dst, mapped.clone(), Some((new_dst, mapped)))
            } else {
                (w.target_node, w.target_pin.clone(), None)
            };

            if let Some((src_id, src_pin)) = mapped_out {
                used_out.entry(src_id).or_default().insert(src_pin);
            }
            if let Some((dst_id, dst_pin)) = mapped_in {
                used_in.entry(dst_id).or_default().insert(dst_pin);
            }
            spawn_connection_from_world(world, final_src, final_src_pin, final_dst, final_dst_pin);
        }
    }
    fn undo(&mut self, world: &mut World) {
        for &new_id in &self.replacement_ids {
            despawn_node_and_prune_wires(world, new_id);
        }
        restore_node_snapshots(
            world,
            &self.snapshots,
            &self.original_wires,
            &[],
            self.parent,
            true,
        );
    }
    fn description(&self) -> String {
        format!(
            "Replace {} Node(s) with {}",
            self.targets.len(),
            self.target_module
        )
    }
}

/// Atomic undo command grouping selected nodes into a named [`NodeGroupDef`].
#[derive(Debug, Clone)]
pub struct GroupNodesCommand {
    group: NodeGroupDef,
    members: Vec<NodeId>,
    prev_groups: Vec<(NodeId, Option<Uuid>)>,
}

impl GroupNodesCommand {
    #[must_use]
    pub fn new(group: NodeGroupDef, members: Vec<NodeId>) -> Box<Self> {
        Box::new(Self {
            group,
            members,
            prev_groups: Vec::new(),
        })
    }
}

impl UndoCommand for GroupNodesCommand {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn execute(&mut self, world: &mut World) {
        let Some(mut state) = world.get_resource_mut::<TonaRackState>() else {
            return;
        };
        if self.prev_groups.is_empty() {
            for &nid in &self.members {
                let prev = state.nodes.get(&nid.0).and_then(|n| n.group_id);
                self.prev_groups.push((nid, prev));
            }
        }
        state.groups.insert(self.group.id, self.group.clone());
        for &nid in &self.members {
            if let Some(nd) = state.nodes.get_mut(&nid.0) {
                nd.group_id = Some(self.group.id);
            }
        }
    }
    fn undo(&mut self, world: &mut World) {
        let Some(mut state) = world.get_resource_mut::<TonaRackState>() else {
            return;
        };
        state.groups.remove(&self.group.id);
        for &(nid, prev) in &self.prev_groups {
            if let Some(nd) = state.nodes.get_mut(&nid.0) {
                nd.group_id = prev;
            }
        }
    }
    fn description(&self) -> String {
        format!("Group {} Nodes ({})", self.members.len(), self.group.name)
    }
}

/// Atomic undo command dissolving one or more [`NodeGroupDef`]s while keeping all member nodes.
#[derive(Debug, Clone)]
pub struct UngroupNodesCommand {
    group_ids: Vec<Uuid>,
    removed_defs: Vec<NodeGroupDef>,
    cleared_members: Vec<(NodeId, Uuid)>,
}

impl UngroupNodesCommand {
    #[must_use]
    pub fn new(group_ids: Vec<Uuid>) -> Box<Self> {
        Box::new(Self {
            group_ids,
            removed_defs: Vec::new(),
            cleared_members: Vec::new(),
        })
    }
}

impl UndoCommand for UngroupNodesCommand {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn execute(&mut self, world: &mut World) {
        let Some(mut state) = world.get_resource_mut::<TonaRackState>() else {
            return;
        };
        let target_set: HashSet<Uuid> = self.group_ids.iter().copied().collect();
        if self.removed_defs.is_empty() && self.cleared_members.is_empty() {
            for &gid in &self.group_ids {
                if let Some(def) = state.groups.get(&gid).cloned() {
                    self.removed_defs.push(def);
                }
            }
            for (&uuid, nd) in &state.nodes {
                if let Some(gid) = nd.group_id
                    && target_set.contains(&gid)
                {
                    self.cleared_members.push((NodeId(uuid), gid));
                }
            }
        }
        for &gid in &self.group_ids {
            state.groups.remove(&gid);
        }
        for &(nid, _) in &self.cleared_members {
            if let Some(nd) = state.nodes.get_mut(&nid.0) {
                nd.group_id = None;
            }
        }
    }
    fn undo(&mut self, world: &mut World) {
        let Some(mut state) = world.get_resource_mut::<TonaRackState>() else {
            return;
        };
        for def in &self.removed_defs {
            state.groups.insert(def.id, def.clone());
        }
        for &(nid, gid) in &self.cleared_members {
            if let Some(nd) = state.nodes.get_mut(&nid.0) {
                nd.group_id = Some(gid);
            }
        }
    }
    fn description(&self) -> String {
        format!("Ungroup {} Group(s)", self.group_ids.len())
    }
}

/// Collects all currently selected [`NodeId`]s sorted deterministically.
pub fn collect_selected_node_ids(world: &mut World) -> Vec<NodeId> {
    let mut q = world.query_filtered::<&NodeId, (With<Selected>, With<NodeViewport>)>();
    let mut ids: Vec<NodeId> = q.iter(world).copied().collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn push_or_run(world: &mut World, mut cmd: Box<dyn UndoCommand>) {
    if world.contains_resource::<UndoStack>() {
        world.resource_scope(|world, mut stack: Mut<UndoStack>| {
            stack.push(cmd, world);
        });
    } else {
        cmd.execute(world);
    }
}

/// Removes all currently selected nodes atomically.
pub fn execute_remove_selected_nodes(world: &mut World) {
    let targets = collect_selected_node_ids(world);
    if targets.is_empty() {
        return;
    }
    if let Some(mut is) = world.get_resource_mut::<crate::ui::interaction::InteractionState>() {
        is.focused_node = None;
    }
    let parent = resolve_graph_world_parent(world, None);
    push_or_run(world, BatchRemoveNodesCommand::new(targets, parent));
}

/// Atomic undo command disconnecting multiple wires in a single step (e.g. port disconnect).
#[derive(Debug, Clone)]
pub struct BatchRemoveConnectionsCommand {
    wires: Vec<Wire>,
}

impl BatchRemoveConnectionsCommand {
    #[must_use]
    pub fn new(wires: Vec<Wire>) -> Box<Self> {
        Box::new(Self { wires })
    }
}

impl UndoCommand for BatchRemoveConnectionsCommand {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn execute(&mut self, world: &mut World) {
        if !world.contains_resource::<AudioGraph>() || !world.contains_resource::<TonaRackState>() {
            return;
        }
        world.resource_scope(|world, mut graph: Mut<AudioGraph>| {
            world.resource_scope(|_, mut state: Mut<TonaRackState>| {
                for w in &self.wires {
                    crate::ui::ui_actions::remove_connection(
                        &mut graph,
                        &mut state,
                        &w.source_node,
                        &w.source_pin,
                        &w.target_node,
                        &w.target_pin,
                    );
                }
            });
        });
    }
    fn undo(&mut self, world: &mut World) {
        for w in &self.wires {
            spawn_connection_from_world(
                world,
                w.source_node,
                w.source_pin.clone(),
                w.target_node,
                w.target_pin.clone(),
            );
        }
    }
    fn description(&self) -> String {
        format!("Disconnect {} Wire(s)", self.wires.len())
    }
}

/// Atomic undo command toggling real DSP and visual bypass state on a single node.
#[derive(Debug, Clone, Copy)]
pub struct ToggleNodeBypassCommand {
    node_id: NodeId,
    old_bypassed: bool,
    new_bypassed: bool,
}

impl ToggleNodeBypassCommand {
    #[must_use]
    pub fn new(node_id: NodeId, old_bypassed: bool, new_bypassed: bool) -> Box<Self> {
        Box::new(Self {
            node_id,
            old_bypassed,
            new_bypassed,
        })
    }

    fn apply(world: &mut World, node_id: NodeId, bypassed: bool) {
        if let Some(ent) = find_entity_by_node_id(world, node_id) {
            if bypassed {
                world
                    .entity_mut(ent)
                    .insert(crate::ui::widgets::blocks_lens::NodeBypassed);
            } else {
                world
                    .entity_mut(ent)
                    .remove::<crate::ui::widgets::blocks_lens::NodeBypassed>();
            }
        }
        if let Some(mut state) = world.get_resource_mut::<TonaRackState>()
            && let Some(nd) = state.nodes.get_mut(&node_id.0)
        {
            nd.metadata
                .insert(crate::core::metadata::IsBypassed(bypassed));
        }
        if let Some(backend) = world.get_resource::<crate::audio::backend::AudioBackend>() {
            backend.send_cmd_with_ack(
                crate::audio::backend::AudioCommand::SetNodeBypass(node_id.into(), bypassed),
                "SetNodeBypass",
                Some(node_id),
            );
        }
    }
}

impl UndoCommand for ToggleNodeBypassCommand {
    fn node_id(&self) -> Option<NodeId> {
        Some(self.node_id)
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn execute(&mut self, world: &mut World) {
        Self::apply(world, self.node_id, self.new_bypassed);
    }
    fn undo(&mut self, world: &mut World) {
        Self::apply(world, self.node_id, self.old_bypassed);
    }
    fn description(&self) -> String {
        if self.new_bypassed {
            "Bypass Node".to_string()
        } else {
            "Enable Node".to_string()
        }
    }
}

/// Single knob parameter transition recorded inside [`BatchUpdateParamsCommand`].
#[derive(Debug, Clone)]
pub struct ParamDeltaEntry {
    pub param_name: String,
    pub old_val: f32,
    pub new_val: f32,
}

/// Atomic undo command applying a batch of parameter updates on a single node (`[Seed]` / `[Snap]`).
#[derive(Debug, Clone)]
pub struct BatchUpdateParamsCommand {
    label: &'static str,
    node_id: NodeId,
    entries: Vec<ParamDeltaEntry>,
}

impl BatchUpdateParamsCommand {
    #[must_use]
    pub fn new(label: &'static str, node_id: NodeId, entries: Vec<ParamDeltaEntry>) -> Box<Self> {
        Box::new(Self {
            label,
            node_id,
            entries,
        })
    }

    fn apply_all(world: &mut World, node_id: NodeId, entries: &[ParamDeltaEntry], use_new: bool) {
        if let Some(mut state) = world.get_resource_mut::<TonaRackState>()
            && let Some(nd) = state.nodes.get_mut(&node_id.0)
        {
            for entry in entries {
                let val = if use_new {
                    entry.new_val
                } else {
                    entry.old_val
                };
                nd.state.set_parameter(
                    &entry.param_name,
                    crate::audio::graph::DataValue::Control(val),
                );
            }
        }
        if let Some(backend) = world.get_resource::<crate::audio::backend::AudioBackend>() {
            for entry in entries {
                let val = if use_new {
                    entry.new_val
                } else {
                    entry.old_val
                };
                let cmd = crate::audio::backend::AudioCommand::UpdateParam(
                    node_id.into(),
                    entry.param_name.clone().into(),
                    val,
                );
                if let Err(err) = backend.command_sender.try_send(cmd) {
                    error!("Failed to send batch UpdateParam to audio thread: {err:?}");
                }
            }
        }
        if let Some(root_ent) = find_entity_by_node_id(world, node_id) {
            let mut stack = vec![root_ent];
            let mut visited = Vec::new();
            while let Some(curr) = stack.pop() {
                visited.push(curr);
                if let Some(children) = world.get::<Children>(curr) {
                    stack.extend(children.iter());
                }
            }
            for ent in visited {
                let matched_val = world
                    .get::<crate::ui::widgets::knob::Knob>(ent)
                    .and_then(|k| {
                        entries
                            .iter()
                            .find(|e| e.param_name == k.param_name)
                            .map(|e| if use_new { e.new_val } else { e.old_val })
                    });
                if let Some(val) = matched_val {
                    if let Some(mut knob) = world.get_mut::<crate::ui::widgets::knob::Knob>(ent) {
                        knob.value = val;
                        knob.effective_value = val;
                    }
                    if let Some(mut enc) = world.get_mut::<vut::widgets::encoder::EncoderState>(ent)
                    {
                        enc.current = val;
                    }
                }
            }
        }
    }
}

impl UndoCommand for BatchUpdateParamsCommand {
    fn node_id(&self) -> Option<NodeId> {
        Some(self.node_id)
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn execute(&mut self, world: &mut World) {
        Self::apply_all(world, self.node_id, &self.entries, true);
    }
    fn undo(&mut self, world: &mut World) {
        Self::apply_all(world, self.node_id, &self.entries, false);
    }
    fn description(&self) -> String {
        format!("{} ({} params)", self.label, self.entries.len())
    }
}

/// Replaces all currently selected nodes with `target_module`, rewiring compatible cables.
pub fn execute_replace_selected_nodes(world: &mut World, target_module: String) {
    let targets = collect_selected_node_ids(world);
    if targets.is_empty() {
        return;
    }
    let has_target_module = world
        .get_resource::<ModuleRegistry>()
        .is_some_and(|reg| reg.get(&target_module).is_some());
    let has_live_snapshot = world
        .get_resource::<TonaRackState>()
        .is_some_and(|st| targets.iter().any(|nid| st.nodes.contains_key(&nid.0)));
    if !has_target_module || !has_live_snapshot {
        return;
    }
    if let Some(mut is) = world.get_resource_mut::<crate::ui::interaction::InteractionState>() {
        is.focused_node = None;
    }
    let parent = resolve_graph_world_parent(world, None);
    push_or_run(
        world,
        BatchReplaceNodesCommand::new(targets, target_module, parent),
    );
}

/// Groups all currently selected nodes (`>= 2`) into a new named [`NodeGroupDef`].
pub fn execute_group_selected_nodes(world: &mut World) {
    let members = collect_selected_node_ids(world);
    if members.len() < 2 {
        return;
    }
    let next_idx = world
        .get_resource::<TonaRackState>()
        .map_or(1usize, |s| s.groups.len() + 1);
    let group = NodeGroupDef {
        id: Uuid::new_v4(),
        name: format!("Group {next_idx}"),
        accent_index: ((next_idx - 1) % usize::from(GROUP_ACCENT_COUNT)) as u8,
    };
    push_or_run(world, GroupNodesCommand::new(group, members));
}

/// Dissolves all groups referenced by the currently selected nodes.
pub fn execute_ungroup_selected_nodes(world: &mut World) {
    let selected = collect_selected_node_ids(world);
    let Some(state) = world.get_resource::<TonaRackState>() else {
        return;
    };
    let mut gids: Vec<Uuid> = selected
        .iter()
        .filter_map(|nid| state.nodes.get(&nid.0).and_then(|nd| nd.group_id))
        .collect();
    gids.sort_unstable();
    gids.dedup();
    if gids.is_empty() {
        return;
    }
    push_or_run(world, UngroupNodesCommand::new(gids));
}

/// Opens the searchable module picker modal in [`MenuContext::ReplaceSelected`] mode.
pub fn open_replace_selected_modal(world: &mut World) {
    let count = collect_selected_node_ids(world).len();
    if count == 0 {
        return;
    }
    let mut win_q = world.query_filtered::<&Window, With<bevy::window::PrimaryWindow>>();
    let center = win_q.iter(world).next().map_or(FALLBACK_MODAL_CENTER, |w| {
        Vec2::new(w.width() * 0.5, w.height() * 0.5)
    });
    if let Some(mut cm) = world.get_resource_mut::<ContextMenuState>() {
        cm.is_open = true;
        cm.position = center;
        cm.context = MenuContext::ReplaceSelected { count };
        cm.search_query.clear();
        cm.submit_first_match = false;
    }
}
