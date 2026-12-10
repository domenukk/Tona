use bevy::{ecs::world::CommandQueue, prelude::*};

use crate::{
    audio::graph::NodeId,
    core::module::ModuleRegistry,
    ui::ui_actions::{DynamicNodeParams, SpawnNodeOptions},
};

/// A command that modifies the audio graph and can be undone/redone.
pub trait UndoCommand: Send + Sync + std::fmt::Debug + 'static {
    /// Executes the command (Redo).
    fn execute(&mut self, world: &mut World);
    /// Reverses the command (Undo).
    fn undo(&mut self, world: &mut World);
    /// Returns a description of the command for UI/Logging.
    fn description(&self) -> String;

    /// Returns the `NodeId` associated with this command, if any.
    fn node_id(&self) -> Option<NodeId> {
        None
    }
    /// For downcasting.
    fn as_any(&self) -> &dyn std::any::Any;
    /// For downcasting.
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any;
}

#[derive(Debug)]
pub struct AddNodeCommand {
    pub node_id: NodeId,
    pub module_name: String,
    pub position: Vec2,
    pub parent: Option<Entity>,
}

impl AddNodeCommand {
    #[must_use]
    pub fn new(
        node_id: NodeId,
        module_name: String,
        position: Vec2,
        parent: Option<Entity>,
    ) -> Box<Self> {
        Box::new(Self {
            node_id,
            module_name,
            position,
            parent,
        })
    }
}

impl UndoCommand for AddNodeCommand {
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
        // We need to use system state to access resources
        world.resource_scope(|world, registry: Mut<ModuleRegistry>| {
            world.resource_scope(|world, mut state: Mut<crate::core::state::TonaRackState>| {
                world.resource_scope(|world, asset_server: Mut<AssetServer>| {
                    // Create a temporary CommandQueue to construct Commands
                    let mut queue = CommandQueue::default();
                    let mut commands = Commands::new(&mut queue, world);

                    crate::ui::ui_actions::spawn_node_dynamic(
                        &mut commands,
                        &asset_server,
                        &registry,
                        &mut state,
                        DynamicNodeParams {
                            name: &self.module_name,
                            pos: self.position,
                            options: SpawnNodeOptions {
                                parent: self.parent,
                                id_override: Some(self.node_id),
                                initial_settings: None,
                                name_override: None,
                            },
                        },
                    );

                    // Apply commands
                    queue.apply(world);
                });
            });
        });
    }

    fn undo(&mut self, world: &mut World) {
        despawn_node_and_prune_wires(world, self.node_id);
    }

    fn description(&self) -> String {
        format!("Add Node: {}", self.module_name)
    }
}

pub(crate) fn find_entity_by_node_id(world: &mut World, node_id: NodeId) -> Option<Entity> {
    let mut query = world.query::<(Entity, &NodeId)>();
    query
        .iter(world)
        .find_map(|(e, id)| (*id == node_id).then_some(e))
}

/// Despawns a node entity, removes it and all incident wires from `TonaRackState` and `AudioGraph`,
/// and emits `WireDisconnected` messages so cables and state stay in sync.
pub(crate) fn despawn_node_and_prune_wires(world: &mut World, node_id: NodeId) {
    if world.contains_resource::<crate::core::state::TonaRackState>() {
        world.resource_scope(|world, mut state: Mut<crate::core::state::TonaRackState>| {
            let entity_to_despawn = find_entity_by_node_id(world, node_id);
            state.nodes.remove(&node_id.0);
            state
                .wires
                .retain(|w| w.source_node != node_id.0 && w.dest_node != node_id.0);

            if let Some(e) = entity_to_despawn {
                crate::ui::world_despawn_recursive(world, e);
            }
        });
    }

    let removed_wires: Vec<crate::audio::graph::Wire> =
        if world.contains_resource::<crate::audio::graph::AudioGraph>() {
            world.resource_scope(|_, mut graph: Mut<crate::audio::graph::AudioGraph>| {
                let mut removed = Vec::new();
                graph.wires.retain(|w| {
                    let connected = w.source_node == node_id || w.target_node == node_id;
                    if connected {
                        removed.push(w.clone());
                    }
                    !connected
                });
                removed
            })
        } else {
            Vec::new()
        };

    for wire in removed_wires {
        world.write_message(crate::audio::graph::WireDisconnected(wire));
    }
}

// Helper to spawn connection with Commands context (can't use ui_actions directly from execute easily without refactor)
pub(crate) fn spawn_connection_from_world(
    world: &mut World,
    source_node: NodeId,
    source_pin: String,
    target_node: NodeId,
    target_pin: String,
) -> Vec<crate::audio::graph::Wire> {
    if source_node == target_node && source_pin == target_pin {
        warn!(
            "Refusing same-port self-loop connection on node {:?}:{}",
            source_node, source_pin
        );
        return Vec::new();
    }
    let wire = crate::audio::graph::Wire {
        source_node,
        source_pin: source_pin.clone(),
        target_node,
        target_pin: target_pin.clone(),
    };

    let replaced = world.resource_scope(|_, mut graph: Mut<crate::audio::graph::AudioGraph>| {
        // Validation handled by caller or assumed valid for Undo/Redo
        graph.add_wire_returning_replaced(wire.clone())
    });

    world.resource_scope(|_, mut state: Mut<crate::core::state::TonaRackState>| {
        for old_wire in &replaced {
            state.wires.retain(|w| {
                !(w.source_node == old_wire.source_node.0
                    && w.source_port == old_wire.source_pin
                    && w.dest_node == old_wire.target_node.0
                    && w.dest_port == old_wire.target_pin)
            });
        }
        // Prevent any duplicate entries on either the source output port or the target input port
        state.wires.retain(|w| {
            let same_target = w.dest_node == target_node.0 && w.dest_port == target_pin;
            let same_source = w.source_node == source_node.0 && w.source_port == source_pin;
            !(same_target || same_source)
        });
        state.wires.push(crate::core::state::WireData {
            source_node: source_node.0,
            source_port: source_pin,
            dest_node: target_node.0,
            dest_port: target_pin,
            color: bevy::color::LinearRgba::from(crate::ui::theme::Theme::WIRE_DEFAULT),
        });
    });

    for old_wire in &replaced {
        world.write_message(crate::audio::graph::WireDisconnected(old_wire.clone()));
    }
    world.write_message(crate::audio::graph::WireConnected(wire));
    replaced
}

fn remove_connection_from_world(
    world: &mut World,
    source_node: NodeId,
    source_pin: &str,
    target_node: NodeId,
    target_pin: &str,
) {
    let wire = crate::audio::graph::Wire {
        source_node,
        source_pin: source_pin.to_string(),
        target_node,
        target_pin: target_pin.to_string(),
    };

    world.resource_scope(|_, mut graph: Mut<crate::audio::graph::AudioGraph>| {
        graph.remove_wire(source_node, source_pin, target_node, target_pin);
    });

    world.resource_scope(|_, mut state: Mut<crate::core::state::TonaRackState>| {
        if let Some(pos) = state.wires.iter().position(|w| {
            w.source_node == source_node.0
                && w.source_port == source_pin
                && w.dest_node == target_node.0
                && w.dest_port == target_pin
        }) {
            state.wires.remove(pos);
        }
    });

    world.write_message(crate::audio::graph::WireDisconnected(wire));
}

#[derive(Debug)]
pub struct RemoveNodeCommand {
    pub node_id: NodeId,
    pub module_name: String,
    // Captured state as JSON string (NodeData is not Clone)
    pub node_data_json: Option<String>,
    pub connected_wires: Vec<crate::audio::graph::Wire>,
    pub parent: Option<Entity>,
    /// The audio node state, received from audio thread after despawn.
    pub audio_node: Option<Box<dyn audio_engine::graph::GraphNode>>,
}

impl RemoveNodeCommand {
    #[must_use]
    pub fn new(node_id: NodeId, module_name: String, parent: Option<Entity>) -> Box<Self> {
        Box::new(Self {
            node_id,
            module_name,
            node_data_json: None,
            connected_wires: Vec::new(),
            parent,
            audio_node: None,
        })
    }

    // Helper to capture state from World before execution
    pub fn capture_state(&mut self, world: &mut World) {
        if let Some(state) = world.get_resource::<crate::core::state::TonaRackState>()
            && let Some(data) = state.nodes.get(&self.node_id.0)
        {
            match serde_json::to_string(data) {
                Ok(json) => self.node_data_json = Some(json),
                Err(err) => error!("Failed to serialize NodeData for Undo capture: {err}"),
            }
        }

        if let Some(graph) = world.get_resource::<crate::audio::graph::AudioGraph>() {
            self.connected_wires = graph
                .wires
                .iter()
                .filter(|w| w.source_node == self.node_id || w.target_node == self.node_id)
                .cloned()
                .collect();
        }
    }
}

impl UndoCommand for RemoveNodeCommand {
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
        if self.node_data_json.is_none() {
            self.capture_state(world);
        }

        despawn_node_and_prune_wires(world, self.node_id);
    }

    fn undo(&mut self, world: &mut World) {
        let resolved_parent = self
            .parent
            .filter(|&e| world.entities().contains(e))
            .or_else(|| {
                world
                    .get_resource::<crate::ui::editor::GraphWorldEntity>()
                    .map(|r| r.0)
                    .filter(|&e| world.entities().contains(e))
            })
            .or_else(|| {
                let mut q =
                    world.query_filtered::<Entity, With<crate::ui::editor::GraphEditorWorld>>();
                q.iter(world).next()
            });
        self.parent = resolved_parent;

        // Restore Node under GraphEditorWorld with its full captured state and wires.
        if let Some(json) = &self.node_data_json {
            let restored = world.resource_scope(|world, registry: Mut<ModuleRegistry>| {
                match crate::core::state::NodeData::from_json_with_registry(json, &registry) {
                    Ok(data) => {
                        world.resource_scope(
                            |world, mut state: Mut<crate::core::state::TonaRackState>| {
                                world.resource_scope(|world, asset_server: Mut<AssetServer>| {
                                    let mut queue = CommandQueue::default();
                                    let mut commands = Commands::new(&mut queue, world);

                                    state.nodes.insert(self.node_id.0, data);

                                    if let Some(data_ref) = state.nodes.get(&self.node_id.0) {
                                        crate::ui::ui_actions::spawn_node_core(
                                            &mut commands,
                                            &asset_server,
                                            crate::ui::ui_actions::SpawnNodeParams::<
                                                std::collections::hash_map::RandomState,
                                            > {
                                                registry: &registry,
                                                name: &self.module_name,
                                                display_name: None,
                                                pos: data_ref.position,
                                                node_id: self.node_id,
                                                parent: self.parent,
                                                initial_settings: None,
                                                node_data: Some(data_ref),
                                            },
                                        );
                                    }

                                    queue.apply(world);
                                });
                            },
                        );
                        true
                    }
                    Err(err) => {
                        error!("Failed to undo node deletion: {err}");
                        false
                    }
                }
            });

            if restored {
                if let Some(audio_node) = self.audio_node.take()
                    && let Some(e) = find_entity_by_node_id(world, self.node_id)
                {
                    world
                        .entity_mut(e)
                        .insert(crate::audio::graph::PendingProcessor(audio_node));
                }
                for wire in &self.connected_wires {
                    spawn_connection_from_world(
                        world,
                        wire.source_node,
                        wire.source_pin.clone(),
                        wire.target_node,
                        wire.target_pin.clone(),
                    );
                }
            }
        }
    }

    fn description(&self) -> String {
        format!("Remove Node: {}", self.module_name)
    }
}

#[derive(Debug)]
pub struct AddConnectionCommand {
    pub source_node: NodeId,
    pub source_pin: String,
    pub target_node: NodeId,
    pub target_pin: String,
    pub displaced_wires: Vec<crate::audio::graph::Wire>,
}

impl AddConnectionCommand {
    #[must_use]
    pub fn new(
        source_node: NodeId,
        source_pin: String,
        target_node: NodeId,
        target_pin: String,
    ) -> Box<Self> {
        Box::new(Self {
            source_node,
            source_pin,
            target_node,
            target_pin,
            displaced_wires: Vec::new(),
        })
    }
}

impl UndoCommand for AddConnectionCommand {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn execute(&mut self, world: &mut World) {
        self.displaced_wires = spawn_connection_from_world(
            world,
            self.source_node,
            self.source_pin.clone(),
            self.target_node,
            self.target_pin.clone(),
        );
    }

    fn undo(&mut self, world: &mut World) {
        remove_connection_from_world(
            world,
            self.source_node,
            &self.source_pin,
            self.target_node,
            &self.target_pin,
        );
        for old_wire in &self.displaced_wires {
            spawn_connection_from_world(
                world,
                old_wire.source_node,
                old_wire.source_pin.clone(),
                old_wire.target_node,
                old_wire.target_pin.clone(),
            );
        }
    }

    fn description(&self) -> String {
        "Add Connection".to_string()
    }
}

#[derive(Debug)]
pub struct RemoveConnectionCommand {
    pub source_node: NodeId,
    pub source_pin: String,
    pub target_node: NodeId,
    pub target_pin: String,
}

impl RemoveConnectionCommand {
    #[must_use]
    pub fn new(
        source_node: NodeId,
        source_pin: String,
        target_node: NodeId,
        target_pin: String,
    ) -> Box<Self> {
        Box::new(Self {
            source_node,
            source_pin,
            target_node,
            target_pin,
        })
    }
}

impl UndoCommand for RemoveConnectionCommand {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn execute(&mut self, world: &mut World) {
        remove_connection_from_world(
            world,
            self.source_node,
            &self.source_pin,
            self.target_node,
            &self.target_pin,
        );
    }

    fn undo(&mut self, world: &mut World) {
        spawn_connection_from_world(
            world,
            self.source_node,
            self.source_pin.clone(),
            self.target_node,
            self.target_pin.clone(),
        );
    }

    fn description(&self) -> String {
        "Remove Connection".to_string()
    }
}

/// Tolerance used when matching audio-thread `ParamUpdated` replies against pending `UpdateParamCommand`s.
const PARAM_REPLY_EPSILON: f32 = 1e-5;

#[derive(Debug)]
pub struct UpdateParamCommand {
    pub node_id: NodeId,
    pub param_name: String,
    pub old_val: f32,
    pub new_val: f32,
    /// Tracks whether `old_val` has already been captured so subsequent Undo/Redo replies cannot corrupt it.
    pub old_val_captured: bool,
}

impl UpdateParamCommand {
    #[must_use]
    pub fn new(node_id: NodeId, param_name: String, old_val: f32, new_val: f32) -> Box<Self> {
        Box::new(Self {
            node_id,
            param_name,
            old_val,
            new_val,
            old_val_captured: false,
        })
    }
}

fn apply_param_value_to_world(world: &mut World, node_id: NodeId, param_name: &str, val: f32) {
    if world.contains_resource::<crate::core::state::TonaRackState>() {
        world.resource_scope(|_, mut state: Mut<crate::core::state::TonaRackState>| {
            if let Some(node_data) = state.nodes.get_mut(&node_id.0) {
                node_data
                    .state
                    .set_parameter(param_name, crate::audio::graph::DataValue::Control(val));
            }
        });
    }
    if world.contains_resource::<crate::audio::backend::AudioBackend>() {
        world.resource_scope(|_, backend: Mut<crate::audio::backend::AudioBackend>| {
            let cmd = crate::audio::backend::AudioCommand::UpdateParam(
                node_id.into(),
                param_name.to_string().into(),
                val,
            );
            if let Err(e) = backend.command_sender.try_send(cmd) {
                error!("Failed to send UpdateParam to audio thread: {:?}", e);
            }
        });
    }
}

impl UndoCommand for UpdateParamCommand {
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
        apply_param_value_to_world(world, self.node_id, &self.param_name, self.new_val);
    }
    fn undo(&mut self, world: &mut World) {
        self.old_val_captured = true;
        apply_param_value_to_world(world, self.node_id, &self.param_name, self.old_val);
    }
    fn description(&self) -> String {
        format!(
            "Update Param: {}.{} = {}",
            self.node_id.0, self.param_name, self.new_val
        )
    }
}

#[derive(Resource, Default, Debug)]
/// The stack of commands for Undo/Redo.
pub struct UndoStack {
    /// List of commands.
    pub stack: Vec<Box<dyn UndoCommand>>,
    /// Current position in the stack (points to the *next* command to redo, or where new commands are inserted).
    /// 0 means empty or all undone. `stack.len()` means all applied.
    pub cursor: usize,
    /// Maximum stack depth.
    pub max_depth: usize,
}

impl UndoStack {
    /// Pushes a new command and executes it immediately.
    /// This clears any existing "redo" commands ahead of the cursor.
    pub fn push(&mut self, mut command: Box<dyn UndoCommand>, world: &mut World) {
        // Truncate stack at cursor (remove redo history)
        if self.cursor < self.stack.len() {
            self.stack.truncate(self.cursor);
        }

        // Execute
        command.execute(world);

        // Push
        self.stack.push(command);
        self.cursor += 1;

        // Limit depth
        if self.max_depth > 0 && self.stack.len() > self.max_depth {
            let overflow = self.stack.len() - self.max_depth;
            self.stack.drain(0..overflow);
            self.cursor = self.cursor.saturating_sub(overflow);
        }
    }

    /// Undoes the last command.
    pub fn undo(&mut self, world: &mut World) {
        if self.cursor > 0 {
            self.cursor -= 1;
            if let Some(cmd) = self.stack.get_mut(self.cursor) {
                info!("Undoing: {}", cmd.description());
                cmd.undo(world);
            }
        }
    }

    /// Redoes the next command.
    pub fn redo(&mut self, world: &mut World) {
        if self.cursor < self.stack.len() {
            if let Some(cmd) = self.stack.get_mut(self.cursor) {
                info!("Redoing: {}", cmd.description());
                cmd.execute(world);
            }
            self.cursor += 1;
        }
    }

    /// Returns `true` when there is at least one command available to undo.
    #[must_use]
    pub const fn can_undo(&self) -> bool {
        self.cursor > 0
    }

    /// Returns `true` when there is at least one undone command available to redo.
    #[must_use]
    pub fn can_redo(&self) -> bool {
        self.cursor < self.stack.len()
    }

    /// Clears all undo and redo history (e.g., when loading a new preset).
    pub fn clear(&mut self) {
        self.stack.clear();
        self.cursor = 0;
    }
}

/// Event to trigger Undo.
#[derive(Event, Debug, Copy, Clone)]
pub struct UndoEvent;
impl bevy::ecs::message::Message for UndoEvent {}

/// Event to trigger Redo.
#[derive(Event, Debug, Copy, Clone)]
pub struct RedoEvent;
impl bevy::ecs::message::Message for RedoEvent {}

/// Plugin for the Undo/Redo system.
#[derive(Debug)]
pub struct UndoPlugin;

impl Plugin for UndoPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(UndoStack {
            stack: Vec::new(),
            cursor: 0,
            max_depth: 50,
        })
        .add_message::<UndoEvent>()
        .add_message::<RedoEvent>()
        .add_systems(Update, undo_input_system)
        .add_systems(Update, undo_event_system)
        .add_systems(Update, poll_undo_queue_system);
    }
}

fn undo_input_system(
    keyboard: Res<ButtonInput<KeyCode>>,
    guard: crate::ui::keybindings::TextInputOrModalGuard,
    mut events_undo: MessageWriter<UndoEvent>,
    mut events_redo: MessageWriter<RedoEvent>,
) {
    if guard.is_blocking_shortcuts() {
        return;
    }
    let ctrl = keyboard.any_pressed([
        KeyCode::ControlLeft,
        KeyCode::ControlRight,
        KeyCode::SuperLeft,
        KeyCode::SuperRight,
    ]);
    let shift = keyboard.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);

    if ctrl && keyboard.just_pressed(KeyCode::KeyZ) {
        if shift {
            events_redo.write(RedoEvent);
        } else {
            events_undo.write(UndoEvent);
        }
    } else if ctrl && keyboard.just_pressed(KeyCode::KeyY) {
        events_redo.write(RedoEvent);
    }
}

fn undo_event_system(
    mut undo_events: MessageReader<UndoEvent>,
    mut redo_events: MessageReader<RedoEvent>,
    mut commands: Commands,
) {
    for _ in undo_events.read() {
        commands.queue(Box::new(|world: &mut World| {
            world.resource_scope(|world, mut stack: Mut<UndoStack>| {
                stack.undo(world);
            });
        }));
    }
    for _ in redo_events.read() {
        commands.queue(Box::new(|world: &mut World| {
            world.resource_scope(|world, mut stack: Mut<UndoStack>| {
                stack.redo(world);
            });
        }));
    }
}

fn poll_undo_queue_system(
    backend: Option<Res<crate::audio::backend::AudioBackend>>,
    mut undo_stack: ResMut<UndoStack>,
) {
    let Some(backend) = backend else {
        return;
    };

    while let Some(action) = backend.undo_queue.try_receive() {
        let active_len = undo_stack.cursor.min(undo_stack.stack.len());
        match action {
            audio_engine::commands::UndoAction::NodeDespawned(id, node) => {
                // Find active RemoveNodeCommand on stack awaiting its despawned audio processor.
                let node_id = crate::audio::graph::NodeId(id.0);
                if let Some(active) = undo_stack.stack.get_mut(..active_len)
                    && let Some(cmd) = active.iter_mut().rev().find(|c| {
                        c.node_id() == Some(node_id)
                            && c.as_any()
                                .downcast_ref::<RemoveNodeCommand>()
                                .is_some_and(|rm| rm.audio_node.is_none())
                    })
                    && let Some(remove_cmd) = cmd.as_any_mut().downcast_mut::<RemoveNodeCommand>()
                {
                    debug!(
                        "Updating RemoveNodeCommand with audio node for {:?}",
                        node_id
                    );
                    remove_cmd.audio_node = Some(node);
                }
            }
            audio_engine::commands::UndoAction::NodeSpawned(id) => {
                debug!("Audio thread confirmed node spawned: {:?}", id);
            }
            audio_engine::commands::UndoAction::ParamUpdated {
                node_id: id,
                name,
                old_value: old_val,
                new_value: new_val,
            } => {
                let node_id = crate::audio::graph::NodeId(id.0);
                // Only scan active commands (`0..cursor`) whose `old_val` has not been captured yet
                // and whose target `new_val` matches this reply so Undo/Redo replies never corrupt `old_val`.
                if let Some(active) = undo_stack.stack.get_mut(..active_len)
                    && let Some(cmd) = active.iter_mut().rev().find(|c| {
                        c.node_id() == Some(node_id)
                            && c.as_any().downcast_ref::<UpdateParamCommand>().is_some_and(
                                |param_cmd| {
                                    param_cmd.param_name == name
                                        && !param_cmd.old_val_captured
                                        && (param_cmd.new_val - new_val).abs()
                                            <= PARAM_REPLY_EPSILON
                                },
                            )
                    })
                {
                    if let Some(param_cmd) = cmd.as_any_mut().downcast_mut::<UpdateParamCommand>() {
                        debug!(
                            "Updating UpdateParamCommand with old value for {:?}:{}",
                            node_id, name
                        );
                        param_cmd.old_val = old_val;
                        param_cmd.old_val_captured = true;
                    }
                } else {
                    debug!(
                        "Ignored ParamUpdated for {:?}:{} = {} (no uncaptured matching active UpdateParamCommand)",
                        node_id, name, old_val
                    );
                }
            }
            audio_engine::commands::UndoAction::ClipEdited {
                track_index,
                clip_index,
                ..
            } => {
                info!(
                    "Audio thread confirmed ClipEdited: track={}, clip={}",
                    track_index, clip_index
                );
            }
            audio_engine::commands::UndoAction::RoutingChanged { old_wires } => {
                info!(
                    "Audio thread confirmed RoutingChanged: {} old wires",
                    old_wires.len()
                );
            }
            audio_engine::commands::UndoAction::MidiEdited {
                track_index,
                clip_index,
                old_events,
            } => {
                info!(
                    "Audio thread confirmed MidiEdited: track={}, clip={}, {} old events",
                    track_index,
                    clip_index,
                    old_events.len()
                );
            }
        }
    }
}

#[derive(Debug)]
pub struct ClipEditedCommand {
    pub track_index: usize,
    pub clip_index: usize,
}

impl UndoCommand for ClipEditedCommand {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn execute(&mut self, _: &mut World) {}
    fn undo(&mut self, _: &mut World) {}
    fn description(&self) -> String {
        format!(
            "Edit Clip (Track {}, Slot {})",
            self.track_index, self.clip_index
        )
    }
}

#[derive(Debug)]
pub struct RoutingChangedCommand {
    pub wire_count: usize,
}

impl UndoCommand for RoutingChangedCommand {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn execute(&mut self, _: &mut World) {}
    fn undo(&mut self, _: &mut World) {}
    fn description(&self) -> String {
        format!("Change Routing ({} connections)", self.wire_count)
    }
}

#[derive(Debug)]
pub struct MidiEditedCommand {
    pub track_index: usize,
    pub clip_index: usize,
    pub event_count: usize,
}

impl UndoCommand for MidiEditedCommand {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
    fn execute(&mut self, _: &mut World) {}
    fn undo(&mut self, _: &mut World) {}
    fn description(&self) -> String {
        format!(
            "Edit MIDI (Track {}, Slot {}, {} events)",
            self.track_index, self.clip_index, self.event_count
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        audio::{
            backend::{AudioBackend, SyncState},
            graph::{AudioGraph, AudioGraphPlugin, AudioNode, WireDisconnected},
        },
        core::state::TonaRackState,
        ui::{
            file_browser::PreviewAudioNode,
            library::{LoadPresetEvent, Preset, handle_load_preset},
        },
    };

    fn setup_graph_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(AudioGraphPlugin)
            .init_resource::<TonaRackState>()
            .init_resource::<UndoStack>();
        app
    }

    fn push_cmd(app: &mut App, cmd: Box<dyn UndoCommand>) {
        app.world_mut()
            .resource_scope(|world, mut stack: Mut<UndoStack>| stack.push(cmd, world));
    }

    fn undo_top(app: &mut App) {
        app.world_mut()
            .resource_scope(|world, mut stack: Mut<UndoStack>| stack.undo(world));
    }

    fn drain_count<M: bevy::ecs::message::Message>(app: &mut App) -> usize {
        app.world_mut()
            .resource_mut::<Messages<M>>()
            .drain()
            .count()
    }

    #[test]
    fn test_add_connection_undo_restores_two_displaced_wires() {
        let mut app = setup_graph_app();
        let (a, b, c, d) = (NodeId::new(), NodeId::new(), NodeId::new(), NodeId::new());

        push_cmd(
            &mut app,
            AddConnectionCommand::new(a, "out".into(), b, "in".into()),
        );
        push_cmd(
            &mut app,
            AddConnectionCommand::new(c, "out".into(), d, "in".into()),
        );
        // Connecting a:out -> d:in displaces BOTH a:out->b:in AND c:out->d:in.
        push_cmd(
            &mut app,
            AddConnectionCommand::new(a, "out".into(), d, "in".into()),
        );

        assert_eq!(app.world().resource::<AudioGraph>().wires.len(), 1);
        assert_eq!(app.world().resource::<TonaRackState>().wires.len(), 1);

        undo_top(&mut app);

        let graph = app.world().resource::<AudioGraph>();
        assert_eq!(graph.wires.len(), 2);
        assert!(
            graph
                .wires
                .iter()
                .any(|w| w.source_node == a && w.target_node == b)
        );
        assert!(
            graph
                .wires
                .iter()
                .any(|w| w.source_node == c && w.target_node == d)
        );
        assert_eq!(app.world().resource::<TonaRackState>().wires.len(), 2);
    }

    #[test]
    fn test_node_removal_and_add_undo_prune_state_wires_and_emit_disconnected() {
        let mut app = setup_graph_app();
        let (node_a, node_b, node_c) = (NodeId::new(), NodeId::new(), NodeId::new());
        app.world_mut().spawn(node_a);
        app.world_mut().spawn(node_b);
        app.world_mut().spawn(node_c);

        push_cmd(
            &mut app,
            AddConnectionCommand::new(node_a, "out".into(), node_b, "in".into()),
        );
        push_cmd(
            &mut app,
            RemoveNodeCommand::new(node_a, "Oscillator".into(), None),
        );

        assert_eq!(app.world().resource::<AudioGraph>().wires.len(), 0);
        assert_eq!(app.world().resource::<TonaRackState>().wires.len(), 0);
        assert_eq!(drain_count::<WireDisconnected>(&mut app), 1);

        spawn_connection_from_world(app.world_mut(), node_c, "out".into(), node_b, "in".into());
        let mut add_cmd = AddNodeCommand::new(node_c, "Oscillator".into(), Vec2::ZERO, None);
        add_cmd.undo(app.world_mut());

        assert_eq!(app.world().resource::<TonaRackState>().wires.len(), 0);
        assert_eq!(drain_count::<WireDisconnected>(&mut app), 1);
    }

    #[test]
    fn test_poll_undo_queue_does_not_corrupt_old_val_on_undo_reply() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<TonaRackState>()
            .insert_resource(AudioBackend::default())
            .init_resource::<UndoStack>()
            .add_systems(Update, poll_undo_queue_system);

        let node_id = NodeId::new();
        push_cmd(
            &mut app,
            UpdateParamCommand::new(node_id, "gain".into(), 0.0, 0.8),
        );

        let push_reply = |app: &mut App, old_value: f32, new_value: f32| {
            let action = audio_engine::commands::UndoAction::ParamUpdated {
                node_id: node_id.into(),
                name: "gain".into(),
                old_value,
                new_value,
            };
            assert!(
                app.world()
                    .resource::<AudioBackend>()
                    .undo_queue
                    .push(action)
                    .is_ok()
            );
            app.update();
        };

        push_reply(&mut app, 0.5, 0.8);
        undo_top(&mut app);
        push_reply(&mut app, 0.8, 0.5);

        let cmd = app.world().resource::<UndoStack>().stack[0]
            .as_any()
            .downcast_ref::<UpdateParamCommand>()
            .expect("First command must be UpdateParamCommand");
        assert_eq!(cmd.old_val, 0.5);
        assert!(cmd.old_val_captured);
    }

    #[test]
    fn test_update_param_without_audio_backend_and_undo_shortcut_modal_guard() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_plugins(UndoPlugin)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<TonaRackState>()
            .init_resource::<vut::FocusManager>();

        let node_id = NodeId::new();
        push_cmd(
            &mut app,
            UpdateParamCommand::new(node_id, "gain".into(), 0.25, 0.75),
        );
        undo_top(&mut app);

        let text_input = app.world_mut().spawn(vut::TextInputState::default()).id();
        app.world_mut()
            .resource_mut::<vut::FocusManager>()
            .focused_entity = Some(text_input);
        {
            let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            kb.press(KeyCode::ControlLeft);
            kb.press(KeyCode::KeyZ);
        }
        app.update();
        assert_eq!(drain_count::<UndoEvent>(&mut app), 0);

        app.world_mut()
            .resource_mut::<vut::FocusManager>()
            .focused_entity = None;
        {
            let mut kb = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            kb.release(KeyCode::KeyZ);
            kb.clear();
            kb.press(KeyCode::KeyZ);
        }
        app.update();
        assert_eq!(drain_count::<UndoEvent>(&mut app), 1);
    }

    #[test]
    fn test_load_preset_clears_undo_stack_preserves_preview_node_and_syncs_timeline() {
        let mut app = setup_graph_app();
        app.add_plugins(AssetPlugin::default())
            .init_asset::<Font>()
            .init_resource::<ModuleRegistry>()
            .insert_resource(AudioBackend::default())
            .init_resource::<SyncState>()
            .add_message::<LoadPresetEvent>()
            .add_systems(Update, handle_load_preset);

        let preview = app.world_mut().spawn((AudioNode, PreviewAudioNode)).id();
        let regular = app.world_mut().spawn(AudioNode).id();
        push_cmd(
            &mut app,
            Box::new(ClipEditedCommand {
                track_index: 0,
                clip_index: 0,
            }),
        );

        app.world_mut()
            .write_message(LoadPresetEvent(Preset::Empty));
        app.update();

        let stack = app.world().resource::<UndoStack>();
        assert!(stack.stack.is_empty() && stack.cursor == 0);
        assert!(app.world().get_entity(preview).is_ok());
        assert!(app.world().get_entity(regular).is_err());
        let timeline = app
            .world()
            .resource::<TonaRackState>()
            .get_global::<audio_engine::modules::timeline::TimelineState>()
            .expect("TimelineState global must be synced on preset load");
        assert!(timeline.playing);
    }
}
