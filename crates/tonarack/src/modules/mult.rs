//! Signal multiplier (Mult) module.
//!
//! This module provides the `MultModule`, which distributes a single
//! input signal to multiple outputs, allowing for complex modulation
//! routing and parallel processing.

use audio_engine::{
    graph::{GraphMessage, GraphNode},
    modules::mult::{MultNode, MultState, UpdatePortCount},
};
use bevy::prelude::*;

use crate::audio::backend::AudioCommand;

/// State to track the number of dynamic output ports.
///
/// The `Mult` module dynamically adjusts its output port count based on
/// active connections in the graph, ensuring a clean UI and efficient
/// processing.
#[derive(Component, Debug)]
pub struct MultPortState {
    /// The `output_count`.
    pub output_count: usize,
}

impl Default for MultPortState {
    fn default() -> Self {
        Self {
            output_count: MULT_MIN_OUTPUTS,
        }
    }
}

#[derive(Debug, Default)]
/// The Mult module definition.
pub struct MultModule;

const ICON_SVG_PATH: &str = "M3 12 H10 M10 12 L19 5 M10 12 H20 M10 12 L19 19 M10 12 h0.01";

impl crate::core::module::TonaRackModule for MultModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn name(&self) -> &'static str {
        "Mult"
    }

    fn category(&self) -> &'static str {
        "Utility"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(MultState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<MultState>(self.name(), raw_json)
    }

    fn spawn_audio_node(&self) -> Box<dyn GraphNode> {
        Box::new(MultNode::default())
    }

    fn spawn_audio_node_with_state(
        &self,
        state: Option<&crate::core::state::NodeData>,
    ) -> Box<dyn GraphNode> {
        let mut node = MultNode::default();
        if let Some(nd) = state {
            self.apply_state_to_audio_node(&mut node, nd);
        }
        Box::new(node)
    }

    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(val) = node_data.state.get_parameter("output_count") {
            node.set_parameter("output_count", val);
        }
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(commands, parent, &MultNode::default());
    }

    fn setup_node_entity(&self, commands: &mut Commands, node_entity: Entity) {
        commands
            .entity(node_entity)
            .insert(MultPortState::default());
    }

    fn plugin(&self, app: &mut App) {
        app.add_systems(
            Update,
            manage_mult_dynamic_ports
                .before(crate::audio::backend::sync_audio_graph)
                .run_if(|q: Query<&MultPortState>| !q.is_empty()),
        );
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(MultNode::NODE_DOC, self.name())
    }
}

/// Minimum number of output ports for a Mult node (`out0` and `out1`).
pub const MULT_MIN_OUTPUTS: usize = 2;

#[derive(Default, Debug)]
struct MultDynamicScratch {
    max_out_idxs: std::collections::HashMap<crate::audio::graph::NodeId, isize>,
    processed_nodes: std::collections::HashSet<crate::audio::graph::NodeId>,
}

#[derive(bevy::ecs::system::SystemParam)]
struct MultSystemParams<'w, 's> {
    audio_graph: Res<'w, crate::audio::graph::AudioGraph>,
    interaction_state: Option<Res<'w, crate::ui::interaction::InteractionState>>,
    state: ResMut<'w, crate::core::state::TonaRackState>,
    q_mult: Query<
        'w,
        's,
        (
            Entity,
            Option<&'static crate::audio::graph::NodeId>,
            &'static mut MultPortState,
        ),
    >,
    q_node_ids: Query<'w, 's, &'static crate::audio::graph::NodeId>,
    q_parents: Query<'w, 's, &'static ChildOf>,
    q_children: Query<'w, 's, &'static Children>,
    q_output_container: Query<'w, 's, Entity, With<crate::ui::widgets::node::NodeOutputContainer>>,
    q_node_definition: Query<'w, 's, &'static mut crate::audio::graph::NodeDefinitionComponent>,
    backend: Res<'w, crate::audio::backend::AudioBackend>,
    sync_state: Res<'w, crate::audio::backend::SyncState>,
    drag_cache: Local<'s, crate::modules::core::DragAnchorCache>,
    scratch: Local<'s, MultDynamicScratch>,
}

fn resolve_mult_root(
    entity: Entity,
    direct_id: Option<&crate::audio::graph::NodeId>,
    q_node_ids: &Query<&crate::audio::graph::NodeId>,
    q_parents: &Query<&ChildOf>,
) -> Option<(Entity, crate::audio::graph::NodeId)> {
    if let Some(id) = direct_id {
        return Some((entity, *id));
    }
    let mut current = entity;
    for _ in 0..6 {
        let Ok(parent) = q_parents.get(current) else {
            break;
        };
        current = parent.0;
        if let Ok(id) = q_node_ids.get(current) {
            return Some((current, *id));
        }
    }
    None
}

/// Computes the target $N + 1$ output port count for a 0-indexed `Mult` node (`out0..out{count-1}`).
#[must_use]
pub fn compute_mult_target_output_count(max_connected_idx: Option<isize>) -> usize {
    let max_idx = max_connected_idx.unwrap_or(-1);
    ((max_idx + 2).max(MULT_MIN_OUTPUTS as isize)) as usize
}

fn manage_mult_dynamic_ports(mut commands: Commands, mut params: MultSystemParams) {
    if params.sync_state.loading_preset {
        return;
    }
    let interaction_changed = params
        .interaction_state
        .as_ref()
        .is_some_and(bevy::prelude::DetectChanges::is_changed);
    let drag_anchors_changed = interaction_changed
        && params
            .drag_cache
            .sync_and_changed(params.interaction_state.as_deref());
    if !params.audio_graph.is_changed() && !params.sync_state.is_changed() && !drag_anchors_changed
    {
        return;
    }

    let (active_drag, detached_anchor) =
        crate::modules::core::DragAnchorCache::extract_anchors(params.interaction_state.as_deref());
    let MultDynamicScratch {
        max_out_idxs,
        processed_nodes,
    } = &mut *params.scratch;
    compute_max_output_indices(
        &params.audio_graph,
        active_drag,
        detached_anchor,
        max_out_idxs,
    );
    processed_nodes.clear();

    for (entity, direct_id, mut port_state) in &mut params.q_mult {
        let Some((root_entity, node_id)) =
            resolve_mult_root(entity, direct_id, &params.q_node_ids, &params.q_parents)
        else {
            continue;
        };
        if !processed_nodes.insert(node_id) {
            continue;
        }
        let Some(container_entity) =
            find_output_container(root_entity, &params.q_children, &params.q_output_container)
        else {
            continue;
        };

        let target_count = compute_mult_target_output_count(max_out_idxs.get(&node_id).copied());
        if target_count == port_state.output_count {
            continue;
        }

        if !params.state.as_ref().nodes.contains_key(&node_id.0)
            || !params.sync_state.spawned_nodes.contains(&node_id)
        {
            continue;
        }

        port_state.output_count = target_count;
        if let Some(node_data) = params.state.nodes.get_mut(&node_id.0) {
            node_data.state.set_parameter(
                "output_count",
                audio_engine::graph::DataValue::Control(target_count as f32),
            );
        }
        send_port_count_update(&params.backend, node_id, target_count);
        rebuild_output_ports(
            &mut commands,
            container_entity,
            target_count,
            &params.q_children,
        );
        update_mult_definition(&mut params.q_node_definition, root_entity, target_count);
    }
}

fn compute_max_output_indices(
    audio_graph: &crate::audio::graph::AudioGraph,
    active_drag: Option<(crate::audio::graph::NodeId, &str)>,
    detached_anchor: Option<(crate::audio::graph::NodeId, &str)>,
    max_out_idxs: &mut std::collections::HashMap<crate::audio::graph::NodeId, isize>,
) {
    max_out_idxs.clear();
    let mut record = |node: crate::audio::graph::NodeId, pin: &str| {
        if let Some(rest) = pin.strip_prefix("out")
            && let Ok(idx) = rest.parse::<isize>()
        {
            max_out_idxs
                .entry(node)
                .and_modify(|m: &mut isize| *m = (*m).max(idx))
                .or_insert(idx);
        }
    };
    for wire in &audio_graph.wires {
        record(wire.source_node, &wire.source_pin);
    }
    for (drag_node, drag_pin) in [active_drag, detached_anchor].into_iter().flatten() {
        record(drag_node, drag_pin);
    }
}

fn find_output_container(
    parent_entity: Entity,
    q_children: &Query<&Children>,
    q_output_container: &Query<Entity, With<crate::ui::widgets::node::NodeOutputContainer>>,
) -> Option<Entity> {
    let Ok(children) = q_children.get(parent_entity) else {
        return None;
    };
    for child in children {
        if q_output_container.contains(*child) {
            return Some(*child);
        }
        if let Ok(body_children) = q_children.get(*child) {
            for body_child in body_children {
                if q_output_container.contains(*body_child) {
                    return Some(*body_child);
                }
            }
        }
    }
    None
}

fn send_port_count_update(
    backend: &crate::audio::backend::AudioBackend,
    node_id: crate::audio::graph::NodeId,
    target_count: usize,
) {
    if let Err(e) = backend
        .command_sender
        .try_send(AudioCommand::SendNodeMessage(
            node_id.into(),
            GraphMessage::Custom(std::sync::Arc::new(UpdatePortCount {
                count: target_count,
            })),
        ))
    {
        error!("Failed to send SendNodeMessage command in mult: {:?}", e);
    }

    if let Err(e) = backend.command_sender.try_send(AudioCommand::ForceRebuild) {
        error!("Failed to send ForceRebuild command in mult: {:?}", e);
    }
}

fn rebuild_output_ports(
    commands: &mut Commands,
    container_entity: Entity,
    target_count: usize,
    q_children: &Query<&Children>,
) {
    use crate::modules::core::OutputPort;

    if let Ok(children) = q_children.get(container_entity) {
        let to_despawn = children.to_vec();
        for child in to_despawn {
            commands.entity(child).try_despawn();
        }
    }

    commands
        .entity(container_entity)
        .with_children(|container| {
            for i in 0..target_count {
                container.spawn(OutputPort {
                    name: format!("out{i}"),
                    data_type: crate::modules::core::PortDataType::Audio,
                });
            }
        });
}

fn update_mult_definition(
    q_node_definition: &mut Query<&mut crate::audio::graph::NodeDefinitionComponent>,
    parent_entity: Entity,
    target_count: usize,
) {
    use audio_engine::graph::DataType;

    if let Ok(mut def) = q_node_definition.get_mut(parent_entity) {
        let mut outputs = Vec::new();
        for i in 0..target_count {
            outputs.push(audio_engine::graph::PortDefinition::new(
                format!("out{i}"),
                vec![DataType::Audio, DataType::Control, DataType::Midi],
                if i == 0 {
                    audio_engine::graph::PortType::Mandatory
                } else {
                    audio_engine::graph::PortType::Optional
                },
                format!("Output Signal {i}"),
            ));
        }
        def.outputs = outputs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mult_target_output_count_n_plus_one_zero_indexed() {
        assert_eq!(compute_mult_target_output_count(None), 2);
        assert_eq!(compute_mult_target_output_count(Some(0)), 2);
        assert_eq!(compute_mult_target_output_count(Some(1)), 3);
        assert_eq!(compute_mult_target_output_count(Some(2)), 4);
        assert_eq!(compute_mult_target_output_count(Some(5)), 7);
    }
}
