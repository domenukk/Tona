//! Multi-channel audio mixer module.
//!
//! This module provides the `MixerModule`, which allows for combining
//! multiple audio signals with individual control over gain and panning.

/// Mixer node and its associated state, re-exported from the engine.
pub use audio_engine::modules::mixer::MixerNode;
use bevy::prelude::*;

use crate::core::module::TonaRackModule;

/// The `Mixer` module provides multi-channel signal summing.
///
/// Each input channel features its own level control, and the module
/// incorporates stereo panning and summing to a master stereo output.
#[derive(Default, Debug)]
pub struct MixerModule;

const ICON_SVG_PATH: &str = "M6 4 V20 M4 10 H8 M12 4 V20 M10 15 H14 M18 4 V20 M16 8 H20";

impl TonaRackModule for MixerModule {
    fn icon_svg_path(&self) -> &'static str {
        ICON_SVG_PATH
    }

    fn documentation(&self) -> &'static str {
        crate::resolve_embedded_module_doc(MixerNode::NODE_DOC, self.name())
    }
    fn name(&self) -> &'static str {
        "Mixer"
    }

    fn default_state(&self) -> Box<dyn crate::core::state::NodeState> {
        Box::new(audio_engine::modules::mixer::MixerState::default())
    }

    fn deserialize_state_json(
        &self,
        raw_json: &str,
    ) -> Result<Box<dyn crate::core::state::NodeState>, String> {
        crate::core::state_serde::deserialize_typed_node_state::<
            audio_engine::modules::mixer::MixerState,
        >(self.name(), raw_json)
    }

    fn category(&self) -> &'static str {
        "Mixing"
    }

    fn spawn_audio_node(&self) -> Box<dyn audio_engine::graph::GraphNode> {
        Box::new(MixerNode::default())
    }

    fn spawn_audio_node_with_state(
        &self,
        state: Option<&crate::core::state::NodeData>,
    ) -> Box<dyn audio_engine::graph::GraphNode> {
        let mut node = MixerNode::default();
        if let Some(data) = state
            && let Some(mixer_state) = data
                .state
                .as_any()
                .downcast_ref::<audio_engine::modules::mixer::MixerState>()
        {
            node.apply_state(mixer_state);
        }
        Box::new(node)
    }

    fn apply_state_to_audio_node(
        &self,
        node: &mut dyn audio_engine::graph::GraphNode,
        node_data: &crate::core::state::NodeData,
    ) {
        if let Some(mixer_state) = node_data
            .state
            .as_any()
            .downcast_ref::<audio_engine::modules::mixer::MixerState>()
        {
            node.handle_message(audio_engine::graph::GraphMessage::Custom(
                std::sync::Arc::new(mixer_state.clone()),
            ));
        }
    }

    fn build_ui(&self, commands: &mut Commands, parent: Entity) {
        // Use automatic builder to spawn ports and controls based on audio_engine definition
        crate::ui::auto_builder::build_automatic_ui(commands, parent, &MixerNode::default());
    }

    fn plugin(&self, app: &mut App) {
        app.add_systems(
            Update,
            (tag_mixer_ui_elements, manage_dynamic_mixer, ApplyDeferred)
                .chain()
                .before(crate::ui::widgets::ports::sync_port_ui),
        );
    }
}

#[derive(Component, Debug, Clone)]
pub struct MixerLaneInfo {
    pub lane: usize,
    pub node_id: crate::audio::graph::NodeId,
}

/// Default initial input channel count spawned by `MixerNode::default()`.
pub const INITIAL_MIXER_LANES: usize = 18;

/// Tracks the highest dynamic input channel count and output port index (`out1..=spawned_max_out`) spawned on a Mixer node.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixerDynamicPortState {
    pub spawned_in_channels: usize,
    pub spawned_max_out: usize,
}

impl Default for MixerDynamicPortState {
    fn default() -> Self {
        Self {
            spawned_in_channels: INITIAL_MIXER_LANES,
            spawned_max_out: 0,
        }
    }
}

type MixerTagAddedFilter = Or<(
    Added<crate::ui::widgets::ports::Port>,
    Added<crate::ui::widgets::knob::Knob>,
    Added<crate::ui::widgets::toggle::Toggle>,
    Added<crate::core::module::ModuleTypeComponent>,
)>;

type MixerUntaggedUiQueries<'w, 's> = (
    Query<'w, 's, (Entity, &'static crate::ui::widgets::ports::Port), Without<MixerLaneInfo>>,
    Query<
        'w,
        's,
        (
            Entity,
            &'static crate::ui::widgets::knob::Knob,
            &'static ChildOf,
        ),
        Without<MixerLaneInfo>,
    >,
    Query<
        'w,
        's,
        (
            Entity,
            &'static crate::ui::widgets::toggle::Toggle,
            &'static ChildOf,
        ),
        Without<MixerLaneInfo>,
    >,
);

type MixerTagNodeQueries<'w, 's> = (
    Query<
        'w,
        's,
        (
            &'static crate::core::module::ModuleTypeComponent,
            &'static crate::audio::graph::NodeId,
        ),
    >,
    Query<'w, 's, (), MixerTagAddedFilter>,
);

/// Maximum parent hierarchy depth traversed when locating a mixer control's owning `NodeId`.
const MIXER_ANCESTOR_SEARCH_DEPTH: usize = 10;

fn tag_mixer_ui_elements(
    mut commands: Commands,
    (q_ports, q_knobs, q_toggles): MixerUntaggedUiQueries,
    (q_nodes, q_added): MixerTagNodeQueries,
    (hierarchy_query, root_node_query): (Query<&ChildOf>, Query<&crate::audio::graph::NodeId>),
    (mut mixer_nodes, mut initialized): (
        Local<std::collections::HashSet<crate::audio::graph::NodeId>>,
        Local<bool>,
    ),
) {
    if *initialized && q_added.is_empty() {
        return;
    }
    *initialized = true;

    mixer_nodes.clear();
    for (mod_type, node_id) in q_nodes.iter() {
        if mod_type.0 == "Mixer" {
            mixer_nodes.insert(*node_id);
        }
    }
    if mixer_nodes.is_empty() {
        return;
    }

    let extract_lane = extract_lane_number;

    let find_node_id = |start_entity: Entity| -> Option<crate::audio::graph::NodeId> {
        let mut current = start_entity;
        for _ in 0..MIXER_ANCESTOR_SEARCH_DEPTH {
            if let Ok(n_id) = root_node_query.get(current) {
                return Some(*n_id);
            }
            if let Ok(p) = hierarchy_query.get(current) {
                current = p.0;
            } else {
                break;
            }
        }
        None
    };

    for (entity, port) in q_ports.iter() {
        if mixer_nodes.contains(&port.node_id) {
            let lane_opt = if port.is_input {
                extract_lane(&port.pin_id)
            } else {
                extract_out_lane_number(&port.pin_id)
            };
            if let Some(lane) = lane_opt {
                commands.entity(entity).insert(MixerLaneInfo {
                    lane,
                    node_id: port.node_id,
                });
            }
        }
    }

    for (entity, knob, parent) in q_knobs.iter() {
        if let Some(node_id) = find_node_id(parent.0)
            && mixer_nodes.contains(&node_id)
            && let Some(lane) = extract_lane(&knob.param_name)
        {
            let info = MixerLaneInfo { lane, node_id };
            commands.entity(parent.0).insert(info.clone());
            commands.entity(entity).insert(info);
        }
    }

    for (entity, toggle, parent) in q_toggles.iter() {
        if let Some(node_id) = find_node_id(parent.0)
            && mixer_nodes.contains(&node_id)
            && let Some(lane) = extract_lane(&toggle.param_name)
        {
            let info = MixerLaneInfo { lane, node_id };
            commands.entity(parent.0).insert(info.clone());
            commands.entity(entity).insert(info);
        }
    }
}

/// Reusable scratch collections avoiding per-event heap allocations in `manage_dynamic_mixer`.
#[derive(Default, Debug)]
pub struct MixerDynamicScratch {
    mixer_nodes: std::collections::HashSet<crate::audio::graph::NodeId>,
    max_lanes: std::collections::HashMap<crate::audio::graph::NodeId, usize>,
    max_out_lanes: std::collections::HashMap<crate::audio::graph::NodeId, usize>,
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct ManageDynamicMixerParams<'w, 's> {
    audio_graph: Res<'w, crate::audio::graph::AudioGraph>,
    interaction_state: Option<Res<'w, crate::ui::interaction::InteractionState>>,
    state: ResMut<'w, crate::core::state::TonaRackState>,
    backend: Res<'w, crate::audio::backend::AudioBackend>,
    sync_state: Res<'w, crate::audio::backend::SyncState>,
    q_nodes: Query<
        'w,
        's,
        (
            &'static crate::core::module::ModuleTypeComponent,
            &'static crate::audio::graph::NodeId,
        ),
    >,
    q_new_elements: Query<'w, 's, Entity, Added<MixerLaneInfo>>,
    q_mixer_roots: Query<
        'w,
        's,
        (
            Entity,
            &'static crate::core::module::ModuleTypeComponent,
            &'static crate::audio::graph::NodeId,
            Option<&'static MixerDynamicPortState>,
        ),
    >,
    q_children: Query<'w, 's, &'static Children>,
    q_input_container: Query<'w, 's, Entity, With<crate::ui::widgets::node::NodeInputContainer>>,
    q_output_container: Query<'w, 's, Entity, With<crate::ui::widgets::node::NodeOutputContainer>>,
    q_param_container: Query<'w, 's, Entity, With<crate::ui::auto_builder::NodeParameterContainer>>,
    q_node_definition: Query<'w, 's, &'static mut crate::audio::graph::NodeDefinitionComponent>,
    drag_cache: Local<'s, crate::modules::core::DragAnchorCache>,
    scratch: Local<'s, MixerDynamicScratch>,
}

impl std::fmt::Debug for ManageDynamicMixerParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ManageDynamicMixerParams").finish()
    }
}

/// Lane prefixes used to extract lane numbers from pin/parameter names.
const MIXER_LANE_PREFIXES: &[&str] = &[
    "in",
    "pan",
    "vol_cv",
    "gain",
    "mute",
    "solo",
    "aux1_send",
    "aux2_send",
    "aux1_pre",
    "aux2_pre",
    "delay",
    "cued",
    "vca_assign",
];

/// Extra lanes to add beyond the maximum connected lane (provides one empty slot).
const EXTRA_LANES_BEYOND_MAX: usize = 2;

/// Extracts the lane number from a pin or parameter name (e.g. "in2" -> Some(2)).
#[must_use]
pub fn extract_lane_number(name: &str) -> Option<usize> {
    for prefix in MIXER_LANE_PREFIXES {
        if let Some(num_str) = name.strip_prefix(prefix)
            && let Ok(num) = num_str.parse::<usize>()
        {
            return Some(num);
        }
    }
    None
}

/// Extracts the output lane number from a pin name (e.g. "out" -> Some(0), "out1" -> Some(1)).
#[must_use]
pub fn extract_out_lane_number(name: &str) -> Option<usize> {
    if name == "out" || name == "out0" {
        return Some(0);
    }
    if let Some(rest) = name.strip_prefix("out")
        && let Ok(lane) = rest.parse::<usize>()
    {
        return Some(lane);
    }
    None
}

/// Returns true if a mixer parameter name is a core per-lane control (`gain`, `pan`, `mute`, `solo`).
#[must_use]
pub fn is_core_mixer_param(name: &str) -> bool {
    const CORE_PREFIXES: &[&str] = &["gain", "pan", "mute", "solo"];
    for prefix in CORE_PREFIXES {
        if let Some(num_str) = name.strip_prefix(prefix)
            && num_str.parse::<usize>().is_ok()
        {
            return true;
        }
    }
    false
}

/// Computes the maximum connected lane index per mixer node from the wire graph into `max_lanes`.
fn compute_max_lanes_from_wires(
    audio_graph: &crate::audio::graph::AudioGraph,
    active_drag: Option<(crate::audio::graph::NodeId, &str)>,
    detached_anchor: Option<(crate::audio::graph::NodeId, &str)>,
    mixer_nodes: &std::collections::HashSet<crate::audio::graph::NodeId>,
    max_lanes: &mut std::collections::HashMap<crate::audio::graph::NodeId, usize>,
) {
    max_lanes.clear();
    for wire in &audio_graph.wires {
        if mixer_nodes.contains(&wire.target_node)
            && let Some(num) = extract_lane_number(&wire.target_pin)
        {
            max_lanes
                .entry(wire.target_node)
                .and_modify(|m: &mut usize| *m = (*m).max(num))
                .or_insert(num);
        }
    }
    for (drag_node, drag_pin) in [active_drag, detached_anchor].into_iter().flatten() {
        if mixer_nodes.contains(&drag_node)
            && let Some(num) = extract_lane_number(drag_pin)
        {
            max_lanes
                .entry(drag_node)
                .and_modify(|m: &mut usize| *m = (*m).max(num))
                .or_insert(num);
        }
    }
}

/// Syncs the mixer channel count with the backend when it differs from `target_lanes`.
///
/// Reads via `ResMut::as_ref()` first so unchanged mixers never trigger a spurious
/// `Changed<TonaRackState>` cascade across unrelated UI systems.
fn sync_mixer_channel_count(
    state: &mut ResMut<crate::core::state::TonaRackState>,
    backend: &crate::audio::backend::AudioBackend,
    spawned_nodes: &std::collections::HashSet<crate::audio::graph::NodeId>,
    node_id: crate::audio::graph::NodeId,
    target_lanes: usize,
) {
    if !spawned_nodes.contains(&node_id) {
        return;
    }

    let current_channels = {
        let Some(node_data) = state.as_ref().nodes.get(&node_id.0) else {
            return;
        };
        if let Some(audio_engine::graph::DataValue::Control(c)) =
            node_data.state.get_parameter("channels")
        {
            c as usize
        } else {
            0
        }
    };

    if current_channels == target_lanes {
        return;
    }

    if let Some(node_data) = state.nodes.get_mut(&node_id.0) {
        node_data.state.set_parameter(
            "channels",
            audio_engine::graph::DataValue::Control(target_lanes as f32),
        );
    }

    if let Err(e) =
        backend
            .command_sender
            .try_send(crate::audio::backend::AudioCommand::SendNodeMessage(
                (node_id).into(),
                audio_engine::graph::GraphMessage::Custom(std::sync::Arc::new(
                    audio_engine::modules::mixer::UpdateMixerChannels {
                        channels: target_lanes,
                    },
                )),
            ))
    {
        bevy::log::error!("Send failed: {:?}", e);
    }
    if let Err(e) = backend
        .command_sender
        .try_send(crate::audio::backend::AudioCommand::ForceRebuild)
    {
        bevy::log::error!("Send failed: {:?}", e);
    }
}

/// Computes the maximum connected output lane index per mixer node from the wire graph into `max_lanes`.
fn compute_max_out_lanes_from_wires(
    audio_graph: &crate::audio::graph::AudioGraph,
    active_drag: Option<(crate::audio::graph::NodeId, &str)>,
    detached_anchor: Option<(crate::audio::graph::NodeId, &str)>,
    mixer_nodes: &std::collections::HashSet<crate::audio::graph::NodeId>,
    max_lanes: &mut std::collections::HashMap<crate::audio::graph::NodeId, usize>,
) {
    max_lanes.clear();
    for wire in &audio_graph.wires {
        if mixer_nodes.contains(&wire.source_node)
            && let Some(num) = extract_out_lane_number(&wire.source_pin)
        {
            max_lanes
                .entry(wire.source_node)
                .and_modify(|m: &mut usize| *m = (*m).max(num))
                .or_insert(num);
        }
    }
    for (drag_node, drag_pin) in [active_drag, detached_anchor].into_iter().flatten() {
        if mixer_nodes.contains(&drag_node)
            && let Some(num) = extract_out_lane_number(drag_pin)
        {
            max_lanes
                .entry(drag_node)
                .and_modify(|m: &mut usize| *m = (*m).max(num))
                .or_insert(num);
        }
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

fn spawn_dynamic_mixer_outputs(
    commands: &mut Commands,
    root_entity: Entity,
    container_entity: Entity,
    start_idx: usize,
    end_idx: usize,
    q_node_definition: &mut Query<&mut crate::audio::graph::NodeDefinitionComponent>,
) {
    commands
        .entity(container_entity)
        .with_children(|container| {
            for i in start_idx..=end_idx {
                container.spawn(crate::modules::core::OutputPort {
                    name: format!("out{i}"),
                    data_type: crate::modules::core::PortDataType::Audio,
                });
            }
        });

    if let Ok(mut def) = q_node_definition.get_mut(root_entity) {
        for i in start_idx..=end_idx {
            let port_name = format!("out{i}");
            if !def.0.outputs.iter().any(|p| p.name == port_name) {
                def.0.outputs.push(audio_engine::graph::PortDefinition::new(
                    port_name,
                    vec![audio_engine::graph::DataType::Audio],
                    audio_engine::graph::PortType::Optional,
                    format!("Main Output {i}"),
                ));
            }
        }
    }
}

fn find_param_container(
    parent_entity: Entity,
    q_children: &Query<&Children>,
    q_param_container: &Query<Entity, With<crate::ui::auto_builder::NodeParameterContainer>>,
) -> Option<Entity> {
    let mut stack = vec![parent_entity];
    while let Some(current) = stack.pop() {
        if q_param_container.contains(current) {
            return Some(current);
        }
        if let Ok(children) = q_children.get(current) {
            for child in children {
                stack.push(*child);
            }
        }
    }
    None
}

const fn map_port_data_type(
    types: &[audio_engine::graph::DataType],
) -> crate::modules::core::PortDataType {
    let mut idx = 0;
    while idx < types.len() {
        if matches!(types[idx], audio_engine::graph::DataType::Audio) {
            return crate::modules::core::PortDataType::Audio;
        }
        if matches!(types[idx], audio_engine::graph::DataType::Midi) {
            return crate::modules::core::PortDataType::Midi;
        }
        idx += 1;
    }
    crate::modules::core::PortDataType::Control
}

fn spawn_dynamic_mixer_inputs(
    commands: &mut Commands,
    root_entity: Entity,
    container_entity: Entity,
    param_container_opt: Option<Entity>,
    start_channel: usize,
    target_channels: usize,
    q_node_definition: &mut Query<&mut crate::audio::graph::NodeDefinitionComponent>,
) {
    use audio_engine::graph::GraphNode;
    let mut resized = MixerNode::default();
    resized.handle_message(audio_engine::graph::GraphMessage::Custom(
        std::sync::Arc::new(audio_engine::modules::mixer::UpdateMixerChannels {
            channels: target_channels,
        }),
    ));
    let resized_def = resized.definition();
    let new_ports: Vec<(String, crate::modules::core::PortDataType)> = resized_def
        .inputs
        .iter()
        .filter(|p| {
            extract_lane_number(&p.name)
                .is_some_and(|lane| (start_channel..target_channels).contains(&lane))
        })
        .map(|p| (p.name.clone(), map_port_data_type(&p.data_types)))
        .collect();

    commands
        .entity(container_entity)
        .with_children(|container| {
            for (name, data_type) in new_ports {
                container.spawn(crate::modules::core::InputPort { name, data_type });
            }
        });

    if let Some(param_container) = param_container_opt {
        for param in resized.parameters() {
            if extract_lane_number(&param.name)
                .is_some_and(|lane| (start_channel..target_channels).contains(&lane))
            {
                crate::ui::auto_builder::spawn_parameter_widget(commands, param_container, &param);
            }
        }
    }

    if let Ok(mut def) = q_node_definition.get_mut(root_entity) {
        def.0.inputs = resized_def.inputs;
    }
}

fn manage_dynamic_mixer(mut commands: Commands, mut params: ManageDynamicMixerParams) {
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
    let has_uninitialized_mixer = params
        .q_mixer_roots
        .iter()
        .any(|(_, m, _, s)| m.0 == "Mixer" && s.is_none());
    if !params.audio_graph.is_changed()
        && params.q_new_elements.is_empty()
        && !params.sync_state.is_changed()
        && !drag_anchors_changed
        && !has_uninitialized_mixer
    {
        return;
    }

    let MixerDynamicScratch {
        mixer_nodes,
        max_lanes,
        max_out_lanes,
    } = &mut *params.scratch;

    mixer_nodes.clear();
    for (mod_type, node_id) in params.q_nodes.iter() {
        if mod_type.0 == "Mixer" {
            mixer_nodes.insert(*node_id);
        }
    }
    if mixer_nodes.is_empty() {
        return;
    }

    let (active_drag, detached_anchor) =
        crate::modules::core::DragAnchorCache::extract_anchors(params.interaction_state.as_deref());

    compute_max_lanes_from_wires(
        &params.audio_graph,
        active_drag,
        detached_anchor,
        mixer_nodes,
        max_lanes,
    );
    compute_max_out_lanes_from_wires(
        &params.audio_graph,
        active_drag,
        detached_anchor,
        mixer_nodes,
        max_out_lanes,
    );

    for (root_entity, mod_type, node_id, opt_state) in &params.q_mixer_roots {
        if mod_type.0 != "Mixer" {
            continue;
        }
        let mut port_state = opt_state.map_or_else(Default::default, |&s| s);
        let required_max_out = max_out_lanes.get(node_id).map_or(1, |&m| m + 2);
        if required_max_out > port_state.spawned_max_out
            && let Some(out_container) =
                find_output_container(root_entity, &params.q_children, &params.q_output_container)
        {
            spawn_dynamic_mixer_outputs(
                &mut commands,
                root_entity,
                out_container,
                port_state.spawned_max_out + 1,
                required_max_out,
                &mut params.q_node_definition,
            );
            port_state.spawned_max_out = required_max_out;
        }

        let target_lanes = match max_lanes.get(node_id) {
            Some(&m) => m + EXTRA_LANES_BEYOND_MAX,
            None => 1,
        };
        if target_lanes > port_state.spawned_in_channels
            && let Some(in_container) =
                find_input_container(root_entity, &params.q_children, &params.q_input_container)
        {
            let param_container_opt =
                find_param_container(root_entity, &params.q_children, &params.q_param_container);
            spawn_dynamic_mixer_inputs(
                &mut commands,
                root_entity,
                in_container,
                param_container_opt,
                port_state.spawned_in_channels,
                target_lanes,
                &mut params.q_node_definition,
            );
            port_state.spawned_in_channels = target_lanes;
        }

        if opt_state.copied() != Some(port_state) {
            commands.entity(root_entity).insert(port_state);
        }
    }

    for &node_id in mixer_nodes.iter() {
        let target_lanes = match max_lanes.get(&node_id) {
            Some(&m) => m + EXTRA_LANES_BEYOND_MAX,
            None => 1,
        };
        sync_mixer_channel_count(
            &mut params.state,
            &params.backend,
            &params.sync_state.spawned_nodes,
            node_id,
            target_lanes,
        );
    }
}
