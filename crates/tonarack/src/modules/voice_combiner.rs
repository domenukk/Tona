pub use audio_engine::modules::voice_combiner::{
    UpdateCombinerCount, VoiceCombinerNode, VoiceCombinerState,
};
use bevy::prelude::*;

use crate::core::module::TonaRackModule;

/// Initial number of voice input lanes spawned by `VoiceCombinerNode::default()`.
pub const INITIAL_VOICE_COMBINER_LANES: usize = 8;

/// Maximum number of voice input lanes exposed on `VoiceCombinerNode`.
pub const MAX_VOICE_COMBINER_LANES: usize = 128;

/// Extra lanes to expose beyond the highest connected voice lane ($N + 1$ spare slot).
const EXTRA_VOICE_LANES_BEYOND_MAX: usize = 2;

/// Minimum number of voice lanes synced to the audio engine.
const MIN_VOICE_COMBINER_LANES: usize = 2;

/// Tracks the highest dynamic voice input port count (`in0..in{spawned_in_channels - 1}`) spawned on a `Voice Combiner` node.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceCombinerPortState {
    pub spawned_in_channels: usize,
}

impl Default for VoiceCombinerPortState {
    fn default() -> Self {
        Self {
            spawned_in_channels: INITIAL_VOICE_COMBINER_LANES,
        }
    }
}

/// Extracts a 0-based voice input lane index from a pin name (`"in0"` .. `"in127"`).
#[must_use]
pub fn extract_voice_lane(name: &str) -> Option<usize> {
    let rest = name.strip_prefix("in")?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match rest.parse::<usize>() {
        Ok(lane) => (lane < MAX_VOICE_COMBINER_LANES).then_some(lane),
        Err(err) => {
            bevy::log::debug!("Voice combiner lane index overflow in '{name}': {err}");
            None
        }
    }
}

/// Sums multiple audio voice inputs into a single stereo output bus with dynamic $N + 1$ lane scaling.
#[derive(Default, Debug)]
pub struct VoiceCombinerModule;

const ICON_SVG_PATH: &str = "M3 5 L12 12 L3 19 M3 12 H20 M17.5 9.5 L20.5 12 L17.5 14.5";

impl TonaRackModule for VoiceCombinerModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(VoiceCombinerNode::NODE_DOC, self.name())
    }

    fn name(&self) -> &'static str {
        "Voice Combiner"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(VoiceCombinerState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<VoiceCombinerState>(
            self.name(),
            raw_json,
        )
    }

    fn category(&self) -> &'static str {
        "Utility"
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(VoiceCombinerNode::default())
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        crate::ui::auto_builder::build_automatic_ui(
            commands,
            parent,
            &VoiceCombinerNode::default(),
        );
    }

    fn plugin(&self, app: &mut App) {
        app.add_systems(
            Update,
            (manage_dynamic_voice_combiner, ApplyDeferred)
                .chain()
                .before(crate::ui::widgets::ports::sync_port_ui),
        );
    }
}

#[derive(Default, Debug)]
struct VoiceCombinerScratch {
    combiner_nodes: std::collections::HashSet<crate::audio::graph::NodeId>,
    max_lanes: std::collections::HashMap<crate::audio::graph::NodeId, usize>,
}

#[derive(bevy::ecs::system::SystemParam)]
struct ManageDynamicVoiceCombinerParams<'w, 's> {
    audio_graph: Res<'w, crate::audio::graph::AudioGraph>,
    interaction_state: Option<Res<'w, crate::ui::interaction::InteractionState>>,
    state: ResMut<'w, crate::core::state::TonaRackState>,
    backend: Res<'w, crate::audio::backend::AudioBackend>,
    sync_state: Res<'w, crate::audio::backend::SyncState>,
    q_nodes: Query<
        'w,
        's,
        (
            Entity,
            &'static crate::core::module::ModuleTypeComponent,
            &'static crate::audio::graph::NodeId,
            Option<&'static VoiceCombinerPortState>,
        ),
    >,
    q_children: Query<'w, 's, &'static Children>,
    q_input_container: Query<'w, 's, Entity, With<crate::ui::widgets::node::NodeInputContainer>>,
    q_node_definition: Query<'w, 's, &'static mut crate::audio::graph::NodeDefinitionComponent>,
    drag_cache: Local<'s, crate::modules::core::DragAnchorCache>,
    scratch: Local<'s, VoiceCombinerScratch>,
}

fn compute_max_voice_lanes(
    audio_graph: &crate::audio::graph::AudioGraph,
    active_drag: Option<(crate::audio::graph::NodeId, &str)>,
    detached_anchor: Option<(crate::audio::graph::NodeId, &str)>,
    combiner_nodes: &std::collections::HashSet<crate::audio::graph::NodeId>,
    max_lanes: &mut std::collections::HashMap<crate::audio::graph::NodeId, usize>,
) {
    max_lanes.clear();
    for wire in &audio_graph.wires {
        if combiner_nodes.contains(&wire.target_node)
            && let Some(lane) = extract_voice_lane(&wire.target_pin)
        {
            max_lanes
                .entry(wire.target_node)
                .and_modify(|m: &mut usize| *m = (*m).max(lane))
                .or_insert(lane);
        }
    }
    for (drag_node, drag_pin) in [active_drag, detached_anchor].into_iter().flatten() {
        if combiner_nodes.contains(&drag_node)
            && let Some(lane) = extract_voice_lane(drag_pin)
        {
            max_lanes
                .entry(drag_node)
                .and_modify(|m: &mut usize| *m = (*m).max(lane))
                .or_insert(lane);
        }
    }
}

fn sync_voice_combiner_count(
    state: &mut ResMut<crate::core::state::TonaRackState>,
    backend: &crate::audio::backend::AudioBackend,
    spawned_nodes: &std::collections::HashSet<crate::audio::graph::NodeId>,
    node_id: crate::audio::graph::NodeId,
    target_lanes: usize,
) {
    if !spawned_nodes.contains(&node_id) {
        return;
    }
    let current_count = {
        let Some(node_data) = state.as_ref().nodes.get(&node_id.0) else {
            return;
        };
        if let Some(audio_engine::graph::DataValue::Control(c)) =
            node_data.state.get_parameter("input_count")
        {
            c as usize
        } else {
            0
        }
    };
    if current_count == target_lanes {
        return;
    }
    if let Some(node_data) = state.nodes.get_mut(&node_id.0) {
        node_data.state.set_parameter(
            "input_count",
            audio_engine::graph::DataValue::Control(target_lanes as f32),
        );
    }
    if let Err(e) =
        backend
            .command_sender
            .try_send(crate::audio::backend::AudioCommand::SendNodeMessage(
                node_id.into(),
                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(
                    UpdateCombinerCount {
                        count: target_lanes,
                    },
                )),
            ))
    {
        bevy::log::error!("Failed to send UpdateCombinerCount: {:?}", e);
    }
    if let Err(e) = backend
        .command_sender
        .try_send(crate::audio::backend::AudioCommand::ForceRebuild)
    {
        bevy::log::error!("Failed to send ForceRebuild for VoiceCombiner: {:?}", e);
    }
}

fn find_input_container(
    parent_entity: Entity,
    q_children: &Query<&Children>,
    q_input_container: &Query<Entity, With<crate::ui::widgets::node::NodeInputContainer>>,
) -> Option<Entity> {
    let Ok(children) = q_children.get(parent_entity) else {
        return None;
    };
    for child in children {
        if q_input_container.contains(*child) {
            return Some(*child);
        }
        if let Ok(body_children) = q_children.get(*child) {
            for body_child in body_children {
                if q_input_container.contains(*body_child) {
                    return Some(*body_child);
                }
            }
        }
    }
    None
}

fn spawn_dynamic_voice_inputs(
    commands: &mut Commands,
    root_entity: Entity,
    container_entity: Entity,
    start_channel: usize,
    target_channels: usize,
    q_node_definition: &mut Query<&mut crate::audio::graph::NodeDefinitionComponent>,
) {
    commands
        .entity(container_entity)
        .with_children(|container| {
            for i in start_channel..target_channels {
                container.spawn(crate::modules::core::InputPort {
                    name: format!("in{i}"),
                    data_type: crate::modules::core::PortDataType::Audio,
                });
            }
        });

    if let Ok(mut def) = q_node_definition.get_mut(root_entity) {
        for i in start_channel..target_channels {
            let port_name = format!("in{i}");
            if !def.0.inputs.iter().any(|p| p.name == port_name) {
                def.0.inputs.push(audio_engine::graph::PortDefinition::new(
                    port_name,
                    vec![audio_engine::graph::DataType::Audio],
                    audio_engine::graph::PortType::Optional,
                    format!("Voice Input {i}"),
                ));
            }
        }
    }
}

fn manage_dynamic_voice_combiner(
    mut commands: Commands,
    mut params: ManageDynamicVoiceCombinerParams,
) {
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

    let VoiceCombinerScratch {
        combiner_nodes,
        max_lanes,
    } = &mut *params.scratch;

    combiner_nodes.clear();
    for (_, mod_type, node_id, _) in params.q_nodes.iter() {
        if mod_type.0 == "Voice Combiner" {
            combiner_nodes.insert(*node_id);
        }
    }
    if combiner_nodes.is_empty() {
        return;
    }

    let (active_drag, detached_anchor) =
        crate::modules::core::DragAnchorCache::extract_anchors(params.interaction_state.as_deref());

    compute_max_voice_lanes(
        &params.audio_graph,
        active_drag,
        detached_anchor,
        combiner_nodes,
        max_lanes,
    );
    for (root_entity, mod_type, node_id, opt_state) in params.q_nodes.iter() {
        if mod_type.0 != "Voice Combiner" {
            continue;
        }
        let target_lanes = match max_lanes.get(node_id) {
            Some(&m) => (m + EXTRA_VOICE_LANES_BEYOND_MAX)
                .clamp(MIN_VOICE_COMBINER_LANES, MAX_VOICE_COMBINER_LANES),
            None => MIN_VOICE_COMBINER_LANES,
        };
        let mut port_state = opt_state.map_or(
            VoiceCombinerPortState {
                spawned_in_channels: INITIAL_VOICE_COMBINER_LANES,
            },
            |&s| s,
        );
        if target_lanes > port_state.spawned_in_channels
            && let Some(in_container) =
                find_input_container(root_entity, &params.q_children, &params.q_input_container)
        {
            spawn_dynamic_voice_inputs(
                &mut commands,
                root_entity,
                in_container,
                port_state.spawned_in_channels,
                target_lanes,
                &mut params.q_node_definition,
            );
            port_state.spawned_in_channels = target_lanes;
            commands.entity(root_entity).insert(port_state);
        }
        sync_voice_combiner_count(
            &mut params.state,
            &params.backend,
            &params.sync_state.spawned_nodes,
            *node_id,
            target_lanes,
        );
    }
}
