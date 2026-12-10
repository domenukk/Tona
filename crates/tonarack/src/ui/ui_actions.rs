use bevy::prelude::*;

use crate::{
    audio::graph::{AudioNode, GraphPosition, HelperNodeName, NodeId},
    core::module::ModuleRegistry,
    ui::widgets::node::spawn_node_shell,
};

#[derive(Default, Debug)]
/// Options for spawning a dynamic node.
pub struct SpawnNodeOptions {
    /// Parent entity to attach the node to.
    pub parent: Option<Entity>,
    /// Optional override for the node ID.
    pub id_override: Option<NodeId>,
    /// Initial parameter settings.
    pub initial_settings: Option<std::collections::HashMap<String, f32>>,
    /// Optional override for the node display name.
    pub name_override: Option<String>,
}

/// Parameters for dynamic node spawning to reduce argument count.
#[derive(Debug)]
pub struct DynamicNodeParams<'a> {
    /// Name of the module/node type.
    pub name: &'a str,
    /// Position in the graph.
    pub pos: Vec2,
    /// Additional options.
    pub options: SpawnNodeOptions,
}

/// Spawns a node dynamically based on module name.
pub fn spawn_node_dynamic(
    commands: &mut Commands,
    asset_server: &AssetServer,
    registry: &ModuleRegistry,
    state: &mut crate::core::state::TonaRackState,
    params: DynamicNodeParams,
) {
    let name = params.name;
    let pos = params.pos;
    let options = params.options;

    debug!("spawn_node_dynamic: name='{}', pos={:?}", name, pos);

    // Check for duplicates if ID is overridden
    if let Some(id) = options.id_override
        && state.nodes.contains_key(&id.0)
    {
        warn!("Skipping duplicate spawn for NodeId {:?}", id);
        return;
    }

    if let Some(module) = registry.get(name) {
        let node_id = options
            .id_override
            .unwrap_or_else(|| NodeId(uuid::Uuid::new_v4()));

        // 1. Add to TonaRackState (Source of Truth)
        state.nodes.insert(
            node_id.0,
            crate::core::state::NodeData {
                state: module.default_state(),
                position: pos,
                metadata: crate::core::state::NodeMetadata::new(),
                group_id: None,
                name: None,
            },
        );

        spawn_node_core(
            commands,
            asset_server,
            SpawnNodeParams {
                registry,
                name,
                display_name: options.name_override.as_deref(),
                pos,
                node_id,
                parent: options.parent,
                initial_settings: options.initial_settings,
                node_data: None, // No NodeData for dynamic spawn (or pass defaults?)
            },
        );
    } else {
        warn!("Module {} not found in registry", name);
    }
}

/// Parameters for spawning a node's UI and Audio components.
///
/// This struct consolidates the arguments for `spawn_node_core` to avoid the `too_many_arguments` lint.
#[derive(Debug)]
pub struct SpawnNodeParams<'a, S: std::hash::BuildHasher = std::collections::hash_map::RandomState>
{
    /// The module registry to look up node definitions.
    pub registry: &'a ModuleRegistry,
    /// The unique name of the module type (e.g. "Oscillator").
    pub name: &'a str,
    /// The display name for the UI (e.g. "Oscillator (Bass)").
    pub display_name: Option<&'a str>,
    /// The initial position of the node in the UI.
    pub pos: Vec2,
    /// The unique ID of the node.
    pub node_id: NodeId,
    /// The parent entity (usually the graph world), if any.
    pub parent: Option<Entity>,
    /// Initial settings to populate the node with.
    pub initial_settings: Option<std::collections::HashMap<String, f32, S>>,
    /// Existing node data (for rehydration), if available.
    pub node_data: Option<&'a crate::core::state::NodeData>,
}

/// Animation duration for node spawn-in effect.
const NODE_SPAWN_ANIM_DURATION: f32 = 0.3;
/// Z position for node entities (above background at 0.0).
const NODE_Z_POSITION: f32 = 10.0;

/// Spawns the visual representation and ECS components for a node.
///
/// This function handles:
/// 1. Creating the root node UI entity.
/// 2. Building the module-specific UI content.
/// 3. Spawning input and output ports.
/// 4. Attaching audio components and physics.
pub fn spawn_node_core<S: std::hash::BuildHasher>(
    commands: &mut Commands,
    asset_server: &AssetServer,
    params: SpawnNodeParams<'_, S>,
) {
    let SpawnNodeParams {
        registry,
        name,
        display_name,
        pos,
        node_id,
        parent,
        initial_settings,
        node_data,
    } = params;
    let Some(module) = registry.get(name) else {
        return;
    };

    let temp_node = module.spawn_audio_node();
    let definition = temp_node.definition();

    let final_name = display_name.unwrap_or(name);
    let node_ui = spawn_node_shell(commands, asset_server, final_name, pos);

    module.build_ui(commands, node_ui.content);
    spawn_node_ports(commands, asset_server, &node_ui, &definition, node_id);

    if let Some(parent) = parent {
        commands.entity(parent).add_child(node_ui.root);
    }

    if module.category() == "Output" {
        commands
            .entity(node_ui.root)
            .insert(crate::modules::output::MasterOutputNode);
    }
    module.setup_node_entity(commands, node_ui.root);

    let settings_map = build_settings_map(initial_settings, node_data);
    attach_node_components(
        commands,
        node_ui.root,
        NodeComponentParams {
            name,
            final_name,
            pos,
            node_id,
            definition,
            settings_map,
            node_data,
        },
    );

    debug!("Spawned dynamic node core {} at {:?}", name, pos);

    if let Some(data) = node_data {
        module.hydrate_node(commands, node_ui.root, data);
    }
}

fn spawn_node_ports(
    commands: &mut Commands,
    asset_server: &AssetServer,
    node_ui: &crate::ui::widgets::node::NodeUiEntities,
    definition: &audio_engine::graph::NodeDefinition,
    node_id: NodeId,
) {
    crate::ui::widgets::ports::spawn_input_ports(
        commands,
        asset_server,
        node_ui.inputs,
        definition,
        node_id,
    );
    crate::ui::widgets::ports::spawn_output_ports(
        commands,
        asset_server,
        node_ui.outputs,
        definition,
        node_id,
    );
}

fn build_settings_map<S: std::hash::BuildHasher>(
    initial_settings: Option<std::collections::HashMap<String, f32, S>>,
    node_data: Option<&crate::core::state::NodeData>,
) -> std::collections::HashMap<String, f32> {
    let mut settings_map: std::collections::HashMap<String, f32> =
        initial_settings.map_or_else(Default::default, |m| m.into_iter().collect());

    if let Some(data) = node_data
        && let Some(knobs) = data.metadata.get::<crate::core::metadata::KnobValues>()
    {
        settings_map.extend(knobs.0.clone());
    }

    settings_map
}

/// Parameters for attaching node components.
struct NodeComponentParams<'a> {
    name: &'a str,
    final_name: &'a str,
    pos: Vec2,
    node_id: NodeId,
    definition: audio_engine::graph::NodeDefinition,
    settings_map: std::collections::HashMap<String, f32>,
    node_data: Option<&'a crate::core::state::NodeData>,
}

fn attach_node_components(commands: &mut Commands, root: Entity, params: NodeComponentParams<'_>) {
    let NodeComponentParams {
        name,
        final_name,
        pos,
        node_id,
        definition,
        settings_map,
        node_data,
    } = params;
    let is_collapsed = node_data
        .and_then(|d| d.metadata.get::<crate::core::metadata::IsCollapsed>())
        .is_some_and(|c| c.0);
    let is_bypassed = node_data
        .and_then(|d| d.metadata.get::<crate::core::metadata::IsBypassed>())
        .is_some_and(|b| b.0);

    let mut root_cmds = commands.entity(root);
    if is_collapsed {
        root_cmds.insert(crate::ui::widgets::node::NodeCollapsed);
    }
    if is_bypassed {
        root_cmds.insert(crate::ui::widgets::blocks_lens::NodeBypassed);
    }

    root_cmds.insert((
        AudioNode,
        node_id,
        GraphPosition(pos),
        HelperNodeName(final_name.to_string()),
        crate::audio::graph::NodeDefinitionComponent(definition),
        vut::animations::AnimationTracks::new(vut::animations::AnimationTrack::new(
            vut::animations::AnimationProperty::ScaleUniform,
            0.0,
            1.0,
            NODE_SPAWN_ANIM_DURATION,
            vut::animations::EaseCurve::BackOut,
        )),
        crate::core::module::ModuleTypeComponent(name.to_string()),
        crate::audio::graph::NodeSettings(settings_map),
        crate::ui::physics::NodePhysics {
            target_position: pos,
            current_position: pos,
            ..Default::default()
        },
        crate::ui::widgets::expansion::NodeExpansion::default(),
        Transform::from_translation(Vec3::new(pos.x, -pos.y, NODE_Z_POSITION)),
        GlobalTransform::default(),
        bevy::camera::visibility::NoFrustumCulling,
        bevy::camera::visibility::RenderLayers::layer(0),
        CommandAckListener {
            node_id: Some(node_id),
            last_ack_id: None,
            last_status: "Pending".to_string(),
            ack_count: 0,
            nack_count: 0,
        },
    ));
}

/// Tracking component attached to UI node entities for command confirmations (ACK/NACK).
#[derive(Component, Debug, Clone)]
pub struct CommandAckListener {
    pub node_id: Option<NodeId>,
    pub last_ack_id: Option<u64>,
    pub last_status: String,
    pub ack_count: usize,
    pub nack_count: usize,
}

/// Routes command ACK and NACK events from the audio backend thread back to UI entities.
pub fn process_command_status_acks(
    mut ack_events: bevy::ecs::message::MessageReader<crate::audio::backend::CommandAck>,
    mut nack_events: bevy::ecs::message::MessageReader<crate::audio::backend::CommandNack>,
    mut listeners: Query<(Entity, &mut CommandAckListener)>,
) {
    for ack in ack_events.read() {
        debug!(
            "Received CommandAck for {}: id={}, node={:?}",
            ack.command_name, ack.command_id, ack.node_id
        );
        for (_, mut listener) in &mut listeners {
            if listener.node_id == ack.node_id || ack.node_id.is_none() {
                listener.last_ack_id = Some(ack.command_id);
                listener.last_status = format!("ACK: {}", ack.command_name);
                listener.ack_count += 1;
            }
        }
    }

    for nack in nack_events.read() {
        warn!(
            "Received CommandNack for {}: id={}, error={}",
            nack.command_name, nack.command_id, nack.error
        );
        for (_, mut listener) in &mut listeners {
            if listener.node_id == nack.node_id || nack.node_id.is_none() {
                listener.last_ack_id = Some(nack.command_id);
                listener.last_status = format!("NACK: {} ({})", nack.command_name, nack.error);
                listener.nack_count += 1;
            }
        }
    }
}

/// Spawns a connection (wire) between two nodes.
///
/// Returns the wire that was replaced (if the target input port already had a
/// connection). Callers that drive the message-based cable system should emit
/// a [`crate::audio::graph::WireDisconnected`] for the returned wire so the
/// visual cable is removed immediately instead of waiting for reconciliation.
pub fn spawn_connection(
    graph: &mut crate::audio::graph::AudioGraph,
    state: &mut crate::core::state::TonaRackState,
    source_node: NodeId,
    source_pin: String,
    target_node: NodeId,
    target_pin: String,
) -> Option<crate::audio::graph::Wire> {
    // Validation
    if source_node == target_node && source_pin == target_pin {
        warn!("Cannot connect port directly to itself");
        return None;
    }

    // Check for existing connection
    for wire in &graph.wires {
        if wire.source_node == source_node
            && wire.source_pin == source_pin
            && wire.target_node == target_node
            && wire.target_pin == target_pin
        {
            debug!("Connection already exists, skipping");
            return None;
        }
    }

    // Note: We allow MANY-to-ONE connections (Summing) for now.
    // But ONE-to-MANY is definitely allowed.

    let removed_wire = spawn_connection_core(
        graph,
        source_node,
        source_pin.clone(),
        target_node,
        target_pin.clone(),
    );

    // Enforce single cable per port (both input and output) in persistent state as well
    state.wires.retain(|w| {
        let same_target = w.dest_node == target_node.0 && w.dest_port == target_pin;
        let same_source = w.source_node == source_node.0 && w.source_port == source_pin;
        !(same_target || same_source)
    });

    // Sync to State
    state.wires.push(crate::core::state::WireData {
        source_node: source_node.0,
        source_port: source_pin.clone(),
        dest_node: target_node.0,
        dest_port: target_pin.clone(),
        color: LinearRgba::from(crate::ui::theme::Theme::WIRE_DEFAULT),
    });

    debug!("Connection spawned: {:?} -> {:?}", source_node, target_node);
    info!(
        "Connection Created: {:?}:{} -> {:?}:{}",
        source_node, source_pin, target_node, target_pin
    );

    removed_wire
}

/// Internal core spawn for connections without state update (for rehydration).
pub fn spawn_connection_core(
    graph: &mut crate::audio::graph::AudioGraph,
    source_node: NodeId,
    source_pin: String,
    target_node: NodeId,
    target_pin: String,
) -> Option<crate::audio::graph::Wire> {
    let wire = crate::audio::graph::Wire {
        source_node,
        source_pin,
        target_node,
        target_pin,
    };
    graph.add_wire(wire)
}

/// Removes a connection (wire) between two nodes.
pub fn remove_connection(
    graph: &mut crate::audio::graph::AudioGraph,
    state: &mut crate::core::state::TonaRackState,
    source_node: &NodeId,
    source_pin: &str,
    target_node: &NodeId,
    target_pin: &str,
) {
    info!(
        "Connection Removed: {:?}:{} -> {:?}:{}",
        source_node, source_pin, target_node, target_pin
    );
    graph.remove_wire(*source_node, source_pin, *target_node, target_pin);
    // Sync state
    if let Some(pos) = state.wires.iter().position(|w| {
        w.source_node == source_node.0
            && w.source_port == source_pin
            && w.dest_node == target_node.0
            && w.dest_port == target_pin
    }) {
        state.wires.remove(pos);
    }
}

/// Removes a node and its connections from the graph and state.
pub fn remove_node(
    commands: &mut Commands,
    graph: &mut crate::audio::graph::AudioGraph,
    state: &mut crate::core::state::TonaRackState,
    node_id: &NodeId,
    entity: Option<Entity>,
    _: &Query<&Children>,
) {
    debug!("Removing node {:?}", node_id);

    // 1. Remove all connected wires
    let mut wires_to_remove = Vec::new();
    for wire in &graph.wires {
        if wire.source_node == *node_id || wire.target_node == *node_id {
            wires_to_remove.push(wire.clone());
        }
    }

    for wire in wires_to_remove {
        remove_connection(
            graph,
            state,
            &wire.source_node,
            &wire.source_pin,
            &wire.target_node,
            &wire.target_pin,
        );
    }

    // 2. Remove from State
    state.nodes.remove(&node_id.0);

    // 3. Despawn Entity (if provided)
    if let Some(e) = entity {
        commands.entity(e).insert((
            vut::animations::AnimationTracks::new(vut::animations::AnimationTrack::new(
                vut::animations::AnimationProperty::ScaleUniform,
                1.0,
                0.0,
                0.3,
                vut::animations::EaseCurve::QuadIn,
            )),
            vut::animations::DespawnOnAnimationComplete,
        ));
    }
}

/// Applies a full `TonaRackState` to the world (spawns nodes, wires, updates resource).
/// Assumes the world is already cleared.
pub fn apply_state_to_world(
    commands: &mut Commands,
    asset_server: &AssetServer,
    registry: &ModuleRegistry,
    audio_graph: &mut crate::audio::graph::AudioGraph,
    current_state: &mut crate::core::state::TonaRackState,
    new_state: crate::core::state::TonaRackState,
    world_root: Option<Entity>,
) {
    // 1. REHYDRATE FROM STATE
    for (uuid, node_data) in &new_state.nodes {
        let module_name = node_data.state.module_name();
        spawn_node_core(
            commands,
            asset_server,
            SpawnNodeParams::<std::collections::hash_map::RandomState> {
                registry,
                name: module_name,
                display_name: None, // Could store in metadata?
                pos: node_data.position,
                node_id: NodeId(*uuid),
                parent: world_root,
                initial_settings: None,
                node_data: Some(node_data),
            },
        );
    }

    // 2. REHYDRATE WIRES
    for wire in &new_state.wires {
        spawn_connection_core(
            audio_graph,
            NodeId(wire.source_node),
            wire.source_port.clone(),
            NodeId(wire.dest_node),
            wire.dest_port.clone(),
        );
    }

    // 3. Update view resource; camera transform updates happen in systems.

    // Replace current state
    *current_state = new_state;
}
