mod capture;
mod dc_blocker;
pub mod ring_policy;
#[cfg(target_arch = "wasm32")]
mod wasm_scheduled;
#[cfg(target_arch = "wasm32")]
pub mod wasm_worklet;

use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

pub use audio_engine::{
    commands::{AudioCommand, RenderWire},
    engine::{AudioDiagnostics, AudioThreadState, MonitorMessage},
};
use bevy::prelude::*;
pub(crate) use capture::AudioContextWrapper;
pub use capture::{
    SessionAudioCapture, SessionAudioRecorder, TONARACK_NO_CPAL_ENV, TONARACK_RECORD_AUDIO_ENV,
    allow_audio_recording_samples, enable_frame_synced_audio_recording,
    wait_for_recorded_samples_drain,
};
use crossbeam_queue::ArrayQueue;

use crate::audio::{feedback::AudioFeedbackReceiver, graph::NodeId};

type AudioNodeData = (
    Entity,
    &'static crate::audio::graph::NodeId,
    &'static crate::core::module::ModuleTypeComponent,
    Option<&'static mut crate::audio::graph::PendingProcessor>,
    Has<crate::modules::output::MasterOutputNode>,
    Option<&'static crate::audio::graph::NodeDefinitionComponent>,
);
type AudioNodeQuery<'w, 's> = Query<'w, 's, AudioNodeData>;

#[derive(Clone, Debug)]
pub struct StatusUpdateEvent(pub audio_engine::status::StatusUpdate);
impl bevy::ecs::message::Message for StatusUpdateEvent {}

#[derive(Clone, Debug)]
pub struct CommandAck {
    pub command_id: u64,
    pub command_name: String,
    pub node_id: Option<NodeId>,
}
impl bevy::ecs::message::Message for CommandAck {}

#[derive(Clone, Debug)]
pub struct CommandNack {
    pub command_id: u64,
    pub command_name: String,
    pub node_id: Option<NodeId>,
    pub error: String,
}
impl bevy::ecs::message::Message for CommandNack {}

const STATUS_QUEUE_CAPACITY: usize = 256;
const COMMAND_QUEUE_CAPACITY: usize = 4096;
const MONITOR_CHANNEL_CAPACITY: usize = 2048;
const DEFAULT_AUDIO_CHANNELS: usize = 2;

#[derive(Resource, Debug)]
pub struct CommandStatusChannel {
    pub next_id: AtomicU64,
    pub ack_queue: Arc<ArrayQueue<CommandAck>>,
    pub nack_queue: Arc<ArrayQueue<CommandNack>>,
}

impl Default for CommandStatusChannel {
    fn default() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            ack_queue: Arc::new(ArrayQueue::new(STATUS_QUEUE_CAPACITY)),
            nack_queue: Arc::new(ArrayQueue::new(STATUS_QUEUE_CAPACITY)),
        }
    }
}

static DROPPED_ACK_COUNT: AtomicU64 = AtomicU64::new(0);
static DROPPED_NACK_COUNT: AtomicU64 = AtomicU64::new(0);

impl CommandStatusChannel {
    pub fn next_command_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Total `CommandAck` messages dropped because `ack_queue` was full.
    #[must_use]
    pub fn dropped_ack_count() -> u64 {
        DROPPED_ACK_COUNT.load(Ordering::Relaxed)
    }

    /// Total `CommandNack` messages dropped because `nack_queue` was full.
    #[must_use]
    pub fn dropped_nack_count() -> u64 {
        DROPPED_NACK_COUNT.load(Ordering::Relaxed)
    }

    pub fn send_ack(&self, ack: CommandAck) {
        match self.ack_queue.push(ack) {
            Ok(()) => {}
            Err(CommandAck { .. }) => {
                DROPPED_ACK_COUNT.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    pub fn send_nack(&self, nack: CommandNack) {
        match self.nack_queue.push(nack) {
            Ok(()) => {}
            Err(CommandNack { .. }) => {
                DROPPED_NACK_COUNT.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

#[cfg(feature = "std")]
#[derive(Resource, Default, Debug)]
pub struct BackgroundRecordingServiceResource(
    pub crate::audio::recording_service::BackgroundRecordingService,
);

#[derive(Debug)]
/// Plugin for the audio backend system (Channel setup & State creation).
pub struct AudioCorePlugin;

impl Plugin for AudioCorePlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<StatusUpdateEvent>()
            .add_message::<CommandAck>()
            .add_message::<CommandNack>()
            .init_resource::<CommandStatusChannel>()
            .init_non_send::<PendingAudioEngine>()
            .add_systems(PreUpdate, poll_status_queue)
            .add_systems(PostUpdate, (sync_audio_graph, log_audio_diagnostics))
            .add_systems(bevy::app::Last, clear_loading_preset);
        #[cfg(feature = "std")]
        app.init_resource::<BackgroundRecordingServiceResource>();
    }
}

#[derive(Debug)]
/// Plugin that starts the CPAL audio backend.
pub struct CpalBackendPlugin;

impl Plugin for CpalBackendPlugin {
    fn build(&self, app: &mut App) {
        #[cfg(not(target_arch = "wasm32"))]
        app.init_non_send::<AudioContextWrapper>();
        #[cfg(target_arch = "wasm32")]
        {
            // Eagerly construct the suspended WebAudio context + worklet/lookahead ring during
            // boot so `modular_synth.html`'s `trackedAudioContexts` captures `ctx` immediately
            // and the user's very first DOM pointer/touch/key gesture unlocks `ctx.resume()`
            // synchronously with zero cold-start hitch.
            if web_sys::window().is_some() && std::env::var_os(TONARACK_NO_CPAL_ENV).is_none() {
                app.init_non_send::<AudioContextWrapper>();
            }
            app.add_systems(Update, init_wasm_audio_on_user_gesture);
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn init_wasm_audio_on_user_gesture(world: &mut World) {
    if world.contains_non_send::<AudioContextWrapper>()
        || !world.contains_non_send::<PendingAudioEngine>()
    {
        return;
    }
    let has_gesture = if let Some(window) = web_sys::window()
        && let Ok(ua) = js_sys::Reflect::get(
            &window.navigator(),
            &wasm_bindgen::JsValue::from_str("userActivation"),
        )
        && !ua.is_undefined()
        && !ua.is_null()
        && let Ok(active) =
            js_sys::Reflect::get(&ua, &wasm_bindgen::JsValue::from_str("hasBeenActive"))
    {
        active.as_bool() == Some(true)
    } else {
        world
            .get_resource::<ButtonInput<MouseButton>>()
            .is_some_and(|b| {
                b.get_just_pressed().next().is_some() || b.get_just_released().next().is_some()
            })
            || world
                .get_resource::<ButtonInput<KeyCode>>()
                .is_some_and(|k| k.get_just_pressed().next().is_some())
            || world
                .get_resource::<Touches>()
                .is_some_and(Touches::any_just_pressed)
    };
    if has_gesture {
        world.init_non_send::<AudioContextWrapper>();
    }
}

/// Point-in-time health snapshot of audio engine and backend SPSC/MPMC queues.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BackendHealthSnapshot {
    pub high_load_count: u32,
    pub last_dsp_micros: u32,
    pub dropped_ack_count: u64,
    pub dropped_nack_count: u64,
    pub dropped_capture_chunks: u64,
    pub dropped_visualizer_status_count: usize,
    pub dropped_video_frames: usize,
}

/// Incremental counter deltas observed since the previous `log_audio_diagnostics` poll.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BackendHealthDeltas {
    pub high_load_blocks: u32,
    pub dropped_acks: u64,
    pub dropped_nacks: u64,
    pub dropped_capture_chunks: u64,
    pub dropped_visualizer_frames: usize,
    pub dropped_video_frames: usize,
}

/// Stateful per-system tracker computing monotonic deltas across [`BackendHealthSnapshot`] polls.
#[derive(Default, Debug)]
pub struct AudioDiagnosticsTracker {
    last: BackendHealthSnapshot,
}

impl AudioDiagnosticsTracker {
    #[must_use]
    pub const fn observe(&mut self, current: BackendHealthSnapshot) -> BackendHealthDeltas {
        let deltas = BackendHealthDeltas {
            high_load_blocks: current
                .high_load_count
                .saturating_sub(self.last.high_load_count),
            dropped_acks: current
                .dropped_ack_count
                .saturating_sub(self.last.dropped_ack_count),
            dropped_nacks: current
                .dropped_nack_count
                .saturating_sub(self.last.dropped_nack_count),
            dropped_capture_chunks: current
                .dropped_capture_chunks
                .saturating_sub(self.last.dropped_capture_chunks),
            dropped_visualizer_frames: current
                .dropped_visualizer_status_count
                .saturating_sub(self.last.dropped_visualizer_status_count),
            dropped_video_frames: current
                .dropped_video_frames
                .saturating_sub(self.last.dropped_video_frames),
        };
        self.last = current;
        deltas
    }
}

fn log_audio_diagnostics(backend: Res<AudioBackend>, mut tracker: Local<AudioDiagnosticsTracker>) {
    let snapshot = backend.health_snapshot();
    let deltas = tracker.observe(snapshot);
    if deltas.high_load_blocks > 0 {
        info!(
            "[AudioThread] High DSP Load detected for {} blocks! Last block: {}µs",
            deltas.high_load_blocks, snapshot.last_dsp_micros
        );
    }
    if deltas.dropped_acks > 0 || deltas.dropped_nacks > 0 {
        warn!(
            "[AudioBackend] Command status queue overflow: dropped_acks=+{} (total={}), dropped_nacks=+{} (total={})",
            deltas.dropped_acks,
            snapshot.dropped_ack_count,
            deltas.dropped_nacks,
            snapshot.dropped_nack_count
        );
    }
    if deltas.dropped_capture_chunks > 0 {
        warn!(
            "[AudioCapture] Dropped {} master audio capture chunks (total={})",
            deltas.dropped_capture_chunks, snapshot.dropped_capture_chunks
        );
    }
    if deltas.dropped_visualizer_frames > 0 || deltas.dropped_video_frames > 0 {
        warn!(
            "[AudioTelemetry] Visual sink queue drops: visualizer_status=+{} (total={}), video_frames=+{} (total={})",
            deltas.dropped_visualizer_frames,
            snapshot.dropped_visualizer_status_count,
            deltas.dropped_video_frames,
            snapshot.dropped_video_frames
        );
    }
}

fn poll_status_queue(
    backend: Res<AudioBackend>,
    mut message_writer: bevy::ecs::message::MessageWriter<StatusUpdateEvent>,
    mut ack_writer: bevy::ecs::message::MessageWriter<CommandAck>,
    mut nack_writer: bevy::ecs::message::MessageWriter<CommandNack>,
) {
    while let Some(update) = backend.status_queue.try_receive() {
        message_writer.write(StatusUpdateEvent(update));
    }
    backend.status_queue.drain_garbage();
    while let Some(ack) = backend.command_channel.ack_queue.pop() {
        ack_writer.write(ack);
    }
    while let Some(nack) = backend.command_channel.nack_queue.pop() {
        nack_writer.write(nack);
    }
    while backend.arranger_gc_queue.pop().is_some() {}
    while backend.custom_msg_gc_queue.pop().is_some() {}
    while backend.node_gc_queue.pop().is_some() {}
}

#[derive(Resource, Debug)]
/// Resource for communicating with the audio backend thread.
pub struct AudioBackend {
    pub command_sender: audio_engine::queues::CommandQueue,
    pub diagnostics: AudioDiagnostics,
    pub status_queue: Arc<audio_engine::queues::StatusQueue>,
    pub undo_queue: Arc<audio_engine::queues::UndoQueue>,
    pub arranger_gc_queue: Arc<ArrayQueue<Box<audio_engine::data_model::arranger::ArrangerState>>>,
    pub custom_msg_gc_queue: Arc<ArrayQueue<Arc<dyn audio_engine::graph::CustomGraphMessage>>>,
    pub node_gc_queue: Arc<ArrayQueue<Box<dyn audio_engine::graph::GraphNode>>>,
    pub command_channel: Arc<CommandStatusChannel>,
    pub active_capture: Option<SessionAudioCapture>,
}

impl AudioBackend {
    /// Returns the active hardware output sample rate in Hz (`48_000.0`, `44_100.0`, etc.).
    #[must_use]
    pub fn live_sample_rate_hz(&self) -> f32 {
        let sr = self.diagnostics.sample_rate_hz.load(Ordering::Acquire);
        if sr > 0 {
            sr as f32
        } else {
            audio_engine::constants::DEFAULT_SAMPLE_RATE
        }
    }

    /// Returns the live unplayed output buffer + driver latency in audio frames.
    #[must_use]
    pub fn live_output_latency_frames(&self) -> u32 {
        self.diagnostics
            .output_latency_frames
            .load(Ordering::Acquire)
    }

    /// Captures a point-in-time [`BackendHealthSnapshot`] across engine and backend queues.
    #[must_use]
    pub fn health_snapshot(&self) -> BackendHealthSnapshot {
        let diag_vis = self
            .diagnostics
            .dropped_visualizer_status_count
            .load(Ordering::Relaxed);
        let global_vis = audio_engine::graph::VisualizerOutput::dropped_status_count();
        BackendHealthSnapshot {
            high_load_count: self.diagnostics.high_load_count.load(Ordering::Relaxed),
            last_dsp_micros: self.diagnostics.last_dsp_micros.load(Ordering::Relaxed),
            dropped_ack_count: CommandStatusChannel::dropped_ack_count(),
            dropped_nack_count: CommandStatusChannel::dropped_nack_count(),
            dropped_capture_chunks: self
                .active_capture
                .as_ref()
                .map_or(0, SessionAudioCapture::dropped_chunks),
            dropped_visualizer_status_count: diag_vis.max(global_vis),
            dropped_video_frames: self
                .diagnostics
                .dropped_video_frames
                .load(Ordering::Relaxed),
        }
    }

    pub fn send_cmd_with_ack(&self, cmd: AudioCommand, name: &str, node_id: Option<NodeId>) {
        let id = self.command_channel.next_command_id();
        match self.command_sender.send(cmd) {
            Ok(()) => self.command_channel.send_ack(CommandAck {
                command_id: id,
                command_name: name.to_string(),
                node_id,
            }),
            Err(e) => {
                error!("Failed to send {} command: {:?}", name, e);
                self.command_channel.send_nack(CommandNack {
                    command_id: id,
                    command_name: name.to_string(),
                    node_id,
                    error: format!("{e:?}"),
                });
            }
        }
    }
}

impl Default for AudioBackend {
    fn default() -> Self {
        Self {
            command_sender: audio_engine::queues::CommandQueue::new(),
            diagnostics: AudioDiagnostics::default(),
            status_queue: Arc::new(audio_engine::queues::StatusQueue::new()),
            undo_queue: Arc::new(audio_engine::queues::UndoQueue::new()),
            arranger_gc_queue: Arc::new(ArrayQueue::new(STATUS_QUEUE_CAPACITY)),
            custom_msg_gc_queue: Arc::new(ArrayQueue::new(STATUS_QUEUE_CAPACITY)),
            node_gc_queue: Arc::new(ArrayQueue::new(STATUS_QUEUE_CAPACITY)),
            command_channel: Arc::new(CommandStatusChannel::default()),
            active_capture: None,
        }
    }
}

#[derive(Debug)]
/// Holds the audio thread state before it is consumed by the driver (CPAL/CLAP).
pub struct PendingAudioEngine {
    pub inner: Option<AudioThreadState>,
    pub rx: audio_engine::queues::CommandQueue,
}

impl FromWorld for PendingAudioEngine {
    fn from_world(world: &mut World) -> Self {
        let tx = audio_engine::queues::CommandQueue::with_capacity(COMMAND_QUEUE_CAPACITY);
        let rx = tx.clone();
        let (monitor_tx, receiver) =
            crossbeam_channel::bounded::<MonitorMessage>(MONITOR_CHANNEL_CAPACITY);
        let mut state = AudioThreadState::new(
            DEFAULT_AUDIO_CHANNELS,
            f64::from(audio_engine::constants::DEFAULT_SAMPLE_RATE),
        )
        .with_monitor(monitor_tx);
        let backend = AudioBackend {
            command_sender: tx,
            ..AudioBackend::default()
        };
        state.status_queue = Some(backend.status_queue.clone());
        state.undo_queue = Some(backend.undo_queue.clone());
        state.arranger_gc_queue = Some(backend.arranger_gc_queue.clone());
        state.custom_msg_gc_queue = Some(backend.custom_msg_gc_queue.clone());
        state.node_gc_queue = Some(backend.node_gc_queue.clone());

        world.insert_resource(backend);
        world.insert_resource(SyncState::default());
        world.insert_resource(AudioFeedbackReceiver { receiver });
        Self {
            inner: Some(state),
            rx,
        }
    }
}

#[derive(Resource, Default, Debug)]
/// State for synchronizing the audio graph.
pub struct SyncState {
    /// Flag to skip synchronization when loading a preset to allow commands to apply.
    pub loading_preset: bool,
    /// Number of wires from the last frame.
    pub last_wire_count: usize,
    /// Hash of all wires from the last frame to detect cable reroutes/swaps.
    pub last_wires_hash: u64,
    /// Number of nodes from the last frame.
    pub last_node_count: usize,
    /// Set of currently spawned nodes (`HashSet` for O(1) contains).
    pub spawned_nodes: HashSet<NodeId>,
    /// Last known master output node.
    pub last_master_node: Option<NodeId>,
    /// Scratch buffer for current nodes to avoid per-frame allocation.
    pub scratch_nodes: Vec<NodeId>,
    /// Scratch buffer for despawing nodes to avoid per-frame allocation.
    pub scratch_despawn: Vec<NodeId>,
    /// Whether any wires were dropped in the last topology update attempt.
    pub has_dropped_wires: bool,
    /// Last known total port count (to detect dynamic port changes).
    pub last_port_sum: usize,
}

#[derive(Event, Clone, Debug)]
pub struct ResetSyncStateEvent;

impl bevy::ecs::message::Message for ResetSyncStateEvent {}

/// Query detecting added or mutated node definitions for incremental graph synchronization.
pub type ChangedNodeDefQuery<'w, 's> = Query<
    'w,
    's,
    (),
    Or<(
        Added<crate::audio::graph::NodeDefinitionComponent>,
        Changed<crate::audio::graph::NodeDefinitionComponent>,
    )>,
>;

/// Synchronizes the Bevy ECS audio graph model with the backend audio thread.
#[derive(bevy::ecs::system::SystemParam)]
pub struct SyncAudioGraphParams<'w, 's> {
    pub commands: Commands<'w, 's>,
    pub graph: Res<'w, crate::audio::graph::AudioGraph>,
    pub q_nodes: AudioNodeQuery<'w, 's>,
    pub backend: Res<'w, AudioBackend>,
    pub state: ResMut<'w, SyncState>,
    pub scheduler: Local<'s, audio_engine::scheduler::GraphScheduler>,
    pub module_registry: Res<'w, crate::core::module::ModuleRegistry>,
    pub tonarack_state: Res<'w, crate::core::state::TonaRackState>,
    pub pending_optimizations: Local<'s, Vec<audio_engine::scheduler::OptimizationAction>>,
    pub local_nodes: Local<'s, Vec<NodeId>>,
    pub q_changed_defs: ChangedNodeDefQuery<'w, 's>,
    pub last_def_count: Local<'s, usize>,
}

impl std::fmt::Debug for SyncAudioGraphParams<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SyncAudioGraphParams")
            .field("graph", &self.graph)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

fn compute_wires_hash(wires: &[crate::audio::graph::Wire]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    wires.hash(&mut hasher);
    hasher.finish()
}

pub fn sync_audio_graph(mut params: SyncAudioGraphParams) {
    if params.state.loading_preset {
        debug!("Skipping sync_audio_graph for one frame while loading preset");
        return;
    }

    params.local_nodes.clear();
    params
        .local_nodes
        .extend(params.q_nodes.iter().map(|(_, id, _, _, _, _)| *id));
    params.local_nodes.sort_unstable();
    params.local_nodes.dedup();

    let mut has_despawn = false;
    for id in &params.state.spawned_nodes {
        if params.local_nodes.binary_search(id).is_err() {
            has_despawn = true;
            break;
        }
    }
    let has_spawn = params.q_nodes.iter().any(|(_, id, mtype, pending, _, _)| {
        params.tonarack_state.nodes.contains_key(&id.0)
            && (pending.is_some()
                || (!params.state.spawned_nodes.contains(id)
                    && params.module_registry.get(&mtype.0).is_some()))
    });
    let (def_count, port_sum) = params.q_nodes.iter().fold(
        (0usize, 0usize),
        |(defs, ports), (_, _, _, _, _, def_opt)| {
            if let Some(def) = def_opt {
                (defs + 1, ports + def.0.inputs.len() + def.0.outputs.len())
            } else {
                (defs, ports)
            }
        },
    );
    let defs_changed = !params.q_changed_defs.is_empty() || def_count != *params.last_def_count;
    let master_node = params
        .q_nodes
        .iter()
        .find(|(_, _, _, _, is_master, _)| *is_master)
        .map(|(_, id, _, _, _, _)| *id);
    let wires_hash = compute_wires_hash(&params.graph.wires);
    let topology_dirty = has_despawn
        || has_spawn
        || defs_changed
        || port_sum != params.state.last_port_sum
        || params.graph.wires.len() != params.state.last_wire_count
        || wires_hash != params.state.last_wires_hash
        || params.local_nodes.len() != params.state.last_node_count;

    if !topology_dirty && master_node == params.state.last_master_node {
        return;
    }
    *params.last_def_count = def_count;

    params.state.scratch_nodes.clone_from(&params.local_nodes);
    params.state.scratch_despawn.clear();

    sync_despawns(&mut params.state, &params.backend);
    let any_spawned = sync_spawns(
        &mut params.commands,
        &mut params.q_nodes,
        &mut params.state,
        &params.backend,
        &params.module_registry,
        &params.tonarack_state,
    );

    let mut definitions = HashMap::with_capacity(params.state.scratch_nodes.len());
    for (_, id, _, _, _, def_opt) in &params.q_nodes {
        if let Some(def) = def_opt {
            definitions.insert(*id, &def.0);
        }
    }

    let invalid_wires = params.state.update_topology(TopologyUpdateParams {
        graph: &params.graph,
        scheduler: &mut params.scheduler,
        backend: &params.backend,
        definitions: &definitions,
        port_sum,
        any_spawned,
        defs_changed,
    });
    if !invalid_wires.is_empty() {
        prune_invalid_wires_and_notify(&mut params.commands, invalid_wires);
    }
    sync_master_node(&params.q_nodes, &mut params.state, &params.backend);
}

const CMD_DESPAWN_NODE: &str = "DespawnNode";
const CMD_SPAWN_NODE: &str = "SpawnNode";
const CMD_UPDATE_TOPOLOGY: &str = "UpdateTopology";
const CMD_SET_MASTER_OUTPUT: &str = "SetMasterOutput";
const NODE_NAME_MIXER: &str = "Mixer";
const NODE_NAME_MASTER_BUS_SNAKE: &str = "master_bus";
const PIN_OUT: &str = "out";
const SUFFIX_METER: &str = "Meter";
const SUFFIX_ANALYZER: &str = "Analyzer";
const NON_CLUSTERABLE_ROUTING_NAMES: [&str; 5] =
    ["Mult", "MasterBus", NODE_NAME_MIXER, "Output", "CV Out"];
const NON_CLUSTERABLE_SINK_NAMES: [&str; 4] =
    ["Visualizer", "DiskWriter", "SamplingRecorder", "MidiOutput"];

fn sync_despawns(state: &mut SyncState, backend: &AudioBackend) {
    state.scratch_despawn.clear();
    for &id in &state.spawned_nodes {
        if state.scratch_nodes.binary_search(&id).is_err() {
            state.scratch_despawn.push(id);
        }
    }
    for &id in &state.scratch_despawn {
        let cmd = AudioCommand::DespawnNode(id.into());
        backend.send_cmd_with_ack(cmd, CMD_DESPAWN_NODE, Some(id));
        state.spawned_nodes.remove(&id);
    }
}

fn sync_spawns(
    commands: &mut Commands,
    q_nodes: &mut AudioNodeQuery,
    state: &mut SyncState,
    backend: &AudioBackend,
    module_registry: &crate::core::module::ModuleRegistry,
    tonarack_state: &crate::core::state::TonaRackState,
) -> bool {
    let mut any_spawned = false;
    for (entity, id, module_type, pending, _, existing_def) in q_nodes {
        if !tonarack_state.nodes.contains_key(&id.0) {
            continue;
        }
        let (dsp_node, should_remove_pending) = if let Some(mut p) = pending {
            let mut extracted_node = std::mem::replace(
                &mut p.0,
                Box::new(crate::modules::amplifier::AmplifierNode::default())
                    as Box<dyn audio_engine::graph::GraphNode>,
            );
            if let Some(node_data) = tonarack_state.nodes.get(&id.0) {
                if let Some(module) = module_registry.get(&module_type.0) {
                    module.apply_state_to_audio_node(extracted_node.as_mut(), node_data);
                } else {
                    for param in extracted_node.parameters() {
                        if let Some(val) = node_data.state.get_parameter(&param.name) {
                            extracted_node.set_parameter(&param.name, val);
                        }
                    }
                }
            }
            (extracted_node, true)
        } else if !state.spawned_nodes.contains(id)
            && let Some(module) = module_registry.get(&module_type.0)
        {
            (
                module.spawn_audio_node_with_state(tonarack_state.nodes.get(&id.0)),
                false,
            )
        } else {
            continue;
        };

        let mut definition = dsp_node.definition();
        if let Some(existing) = existing_def {
            for input in &existing.0.inputs {
                if !definition.inputs.iter().any(|p| p.name == input.name) {
                    definition.inputs.push(input.clone());
                }
            }
            for output in &existing.0.outputs {
                if !definition.outputs.iter().any(|p| p.name == output.name) {
                    definition.outputs.push(output.clone());
                }
            }
        }
        backend.send_cmd_with_ack(
            AudioCommand::SpawnNode((*id).into(), dsp_node),
            CMD_SPAWN_NODE,
            Some(*id),
        );
        let persisted_bypass = tonarack_state
            .nodes
            .get(&id.0)
            .and_then(|nd| nd.metadata.get::<crate::core::metadata::IsBypassed>())
            .is_some_and(|b| b.0);
        if persisted_bypass
            && let Err(e) = backend
                .command_sender
                .send(AudioCommand::SetNodeBypass((*id).into(), true))
        {
            warn!("Failed to apply initial SetNodeBypass on node {id:?}: {e:?}");
        }
        state.spawned_nodes.insert(*id);

        let mut entity_cmds = commands.entity(entity);
        entity_cmds.insert(crate::audio::graph::NodeDefinitionComponent(definition));
        if persisted_bypass {
            entity_cmds.insert(crate::ui::widgets::blocks_lens::NodeBypassed);
        }
        if should_remove_pending {
            entity_cmds.remove::<crate::audio::graph::PendingProcessor>();
        }
        any_spawned = true;
    }
    any_spawned
}

fn resolve_wire_ports(
    w: &crate::audio::graph::Wire,
    src_def: &audio_engine::graph::NodeDefinition,
    tgt_def: &audio_engine::graph::NodeDefinition,
) -> Option<(usize, usize)> {
    let src_port = if src_def.name == NODE_NAME_MIXER || src_def.name == NODE_NAME_MASTER_BUS_SNAKE
    {
        // Dynamic N+1 `out1`, `out2`, ... ports are labeled "Main Output {i}" and mirror `out`;
        // explicit aux/cue pins (`aux1_out`, `aux2_out`, `cue_out`) resolve directly by name.
        let mapped = match w.source_pin.as_str() {
            pin if pin.starts_with(PIN_OUT) => PIN_OUT,
            pin => pin,
        };
        src_def
            .outputs
            .iter()
            .position(|p| p.name == mapped)
            .or_else(|| src_def.outputs.iter().position(|p| p.name == PIN_OUT))
    } else {
        src_def.outputs.iter().position(|p| p.name == w.source_pin)
    }?;
    let tgt_port = tgt_def.inputs.iter().position(|p| p.name == w.target_pin)?;
    Some((src_port, tgt_port))
}

fn compute_render_wires<S: std::hash::BuildHasher>(
    wires: &[crate::audio::graph::Wire],
    execution_order: &[Vec<audio_engine::graph::ExecutionUnit>],
    definitions: &HashMap<crate::audio::graph::NodeId, &audio_engine::graph::NodeDefinition, S>,
) -> Vec<RenderWire> {
    let node_info =
        audio_engine::scheduler::GraphScheduler::build_node_location_map(execution_order);
    wires
        .iter()
        .filter_map(|w| {
            let (src_id, tgt_id) = (w.source_node.into(), w.target_node.into());
            if !node_info.contains_key(&src_id) || !node_info.contains_key(&tgt_id) {
                return None;
            }
            let feedback = audio_engine::scheduler::GraphScheduler::is_feedback_wire_with_map(
                &node_info, &src_id, &tgt_id,
            );
            let (source_port, target_port) = resolve_wire_ports(
                w,
                definitions.get(&w.source_node)?,
                definitions.get(&w.target_node)?,
            )?;
            Some(RenderWire {
                source: src_id,
                source_port,
                target: tgt_id,
                target_port,
                feedback,
            })
        })
        .collect()
}

pub struct TopologyUpdateParams<'a> {
    pub graph: &'a crate::audio::graph::AudioGraph,
    pub scheduler: &'a mut audio_engine::scheduler::GraphScheduler,
    pub backend: &'a AudioBackend,
    pub definitions: &'a HashMap<NodeId, &'a audio_engine::graph::NodeDefinition>,
    pub port_sum: usize,
    pub any_spawned: bool,
    pub defs_changed: bool,
}

impl std::fmt::Debug for TopologyUpdateParams<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TopologyUpdateParams")
            .field("graph", &self.graph)
            .field("port_sum", &self.port_sum)
            .field("any_spawned", &self.any_spawned)
            .field("defs_changed", &self.defs_changed)
            .finish_non_exhaustive()
    }
}

impl SyncState {
    /// Updates the backend topology, returning any permanently invalid wires (where both endpoint
    /// definitions exist yet ports are unknown, incompatible, or form a non-Audio self-loop).
    pub fn update_topology(
        &mut self,
        params: TopologyUpdateParams<'_>,
    ) -> Vec<(crate::audio::graph::Wire, String)> {
        let node_count = self.scratch_nodes.len();
        let wire_count = params.graph.wires.len();
        let wires_hash = compute_wires_hash(&params.graph.wires);
        let force =
            params.any_spawned || params.defs_changed || params.port_sum != self.last_port_sum;
        if !force
            && wire_count == self.last_wire_count
            && wires_hash == self.last_wires_hash
            && node_count == self.last_node_count
        {
            return Vec::new();
        }
        let engine_nodes: Vec<audio_engine::NodeId> =
            self.scratch_nodes.iter().map(|&id| id.into()).collect();
        let (engine_wires, has_dropped, invalid_wires) =
            build_engine_wires(&params.graph.wires, params.definitions);
        self.last_wire_count = wire_count;
        self.last_wires_hash = wires_hash;
        self.last_node_count = node_count;
        self.last_port_sum = params.port_sum;
        self.has_dropped_wires = has_dropped;

        params.scheduler.non_clusterable.clear();
        for (&id, &def) in params.definitions {
            if def.outputs.is_empty()
                || def.outputs.len() > 1
                || NON_CLUSTERABLE_ROUTING_NAMES.contains(&def.name.as_str())
                || NON_CLUSTERABLE_SINK_NAMES.contains(&def.name.as_str())
                || def.name.ends_with(SUFFIX_METER)
                || def.name.ends_with(SUFFIX_ANALYZER)
            {
                params.scheduler.non_clusterable.insert(id.into());
            }
        }
        params.scheduler.analyze_graph(&engine_nodes, &engine_wires);
        let valid_graph_wires: Vec<crate::audio::graph::Wire> = params
            .graph
            .wires
            .iter()
            .filter(|w| !invalid_wires.iter().any(|(bad, _)| bad == *w))
            .cloned()
            .collect();
        let render_wires = compute_render_wires(
            &valid_graph_wires,
            &params.scheduler.execution_order,
            params.definitions,
        );
        let execution_order = params.scheduler.execution_order.clone();
        let engine_definitions: Vec<_> = params
            .definitions
            .iter()
            .map(|(&id, &def)| (id.into(), (*def).clone()))
            .collect();
        params.backend.send_cmd_with_ack(
            AudioCommand::UpdateTopology {
                wires: render_wires,
                execution_order,
                definitions: engine_definitions,
                modulations: Vec::new(),
            },
            CMD_UPDATE_TOPOLOGY,
            None,
        );
        invalid_wires
    }
}

fn prune_invalid_wires_and_notify(
    commands: &mut Commands,
    invalid_wires: Vec<(crate::audio::graph::Wire, String)>,
) {
    #[cfg(feature = "std")]
    let summary = invalid_wires
        .first()
        .map(|(_, reason)| format!("Disconnected invalid cable: {reason}"));
    commands.queue(move |world: &mut World| {
        for (bad_wire, reason) in &invalid_wires {
            warn!(
                "Pruning invalid wire {:?}:{} -> {:?}:{} ({reason})",
                bad_wire.source_node,
                bad_wire.source_pin,
                bad_wire.target_node,
                bad_wire.target_pin
            );
            if let Some(mut graph) = world.get_resource_mut::<crate::audio::graph::AudioGraph>() {
                graph.remove_wire(
                    bad_wire.source_node,
                    &bad_wire.source_pin,
                    bad_wire.target_node,
                    &bad_wire.target_pin,
                );
            }
            if let Some(mut state) = world.get_resource_mut::<crate::core::state::TonaRackState>() {
                state.wires.retain(|w| {
                    !(w.source_node == bad_wire.source_node.0
                        && w.source_port == bad_wire.source_pin
                        && w.dest_node == bad_wire.target_node.0
                        && w.dest_port == bad_wire.target_pin)
                });
            }
            world.write_message(crate::audio::graph::WireDisconnected(bad_wire.clone()));
        }
        #[cfg(feature = "std")]
        if let Some(msg) = summary {
            let now = world
                .get_resource::<Time>()
                .map_or(0.0, Time::elapsed_secs_f64);
            if let Some(mut toast) =
                world.get_resource_mut::<crate::audio::persistence::PersistenceStatusToast>()
            {
                toast.set_warning(msg, now);
            }
        }
    });
}

/// Converts UI wires to engine wires, deferring wires whose endpoint definitions are still spawning
/// and returning permanently invalid wires (missing/incompatible ports or non-Audio self-loops).
fn build_engine_wires<S: std::hash::BuildHasher>(
    wires: &[crate::audio::graph::Wire],
    definitions: &HashMap<NodeId, &audio_engine::graph::NodeDefinition, S>,
) -> (
    Vec<audio_engine::graph::Wire>,
    bool,
    Vec<(crate::audio::graph::Wire, String)>,
) {
    let mut had_dropped = false;
    let mut invalid_wires = Vec::new();
    let engine_wires = wires
        .iter()
        .filter_map(|w| {
            let (Some(src_def), Some(tgt_def)) = (
                definitions.get(&w.source_node),
                definitions.get(&w.target_node),
            ) else {
                had_dropped = true;
                return None;
            };
            let Some((output_port, input_port)) = resolve_wire_ports(w, src_def, tgt_def) else {
                had_dropped = true;
                let missing_pin = if src_def.outputs.iter().all(|p| p.name != w.source_pin) {
                    &w.source_pin
                } else {
                    &w.target_pin
                };
                invalid_wires.push((
                    w.clone(),
                    crate::ui::interaction::ConnectionRejectionReason::UnknownPort {
                        pin: missing_pin.clone(),
                    }
                    .ui_message(),
                ));
                return None;
            };
            let src_types = &src_def.outputs[output_port].data_types;
            let dst_types = &tgt_def.inputs[input_port].data_types;
            if let Err(reason) =
                crate::ui::interaction::connection_rules::validate_directed_port_types(
                    w.source_node,
                    &w.source_pin,
                    src_types,
                    w.target_node,
                    &w.target_pin,
                    dst_types,
                )
            {
                had_dropped = true;
                invalid_wires.push((w.clone(), reason.ui_message()));
                return None;
            }
            Some(audio_engine::graph::Wire {
                output_node: w.source_node.into(),
                output_port,
                input_node: w.target_node.into(),
                input_port,
            })
        })
        .collect();
    (engine_wires, had_dropped, invalid_wires)
}

pub fn sync_master_node(q_nodes: &AudioNodeQuery, state: &mut SyncState, backend: &AudioBackend) {
    let master_node = q_nodes
        .iter()
        .find(|(_, _, _, _, is_master, _)| *is_master)
        .map(|(_, id, _, _, _, _)| *id);
    if state.last_master_node != master_node {
        state.last_master_node = master_node;
        backend.send_cmd_with_ack(
            AudioCommand::SetMasterOutput(master_node.map(Into::into)),
            CMD_SET_MASTER_OUTPUT,
            master_node,
        );
    }
}

pub fn clear_loading_preset(mut sync_state: ResMut<SyncState>) {
    if sync_state.loading_preset {
        sync_state.loading_preset = false;
    }
}

#[cfg(test)]
mod tests;
