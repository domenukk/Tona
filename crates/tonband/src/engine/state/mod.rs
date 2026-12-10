use alloc::{boxed::Box, sync::Arc, vec, vec::Vec};

#[cfg(feature = "std")]
use crossbeam_channel::Sender;
use hashbrown::HashMap;

#[cfg(feature = "std")]
use crate::engine::types::MonitorMessage;
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
use crate::engine::types::ParallelTask;
use crate::{
    commands::{MidiParameterMapping, RenderWire},
    dsp::DelayLine,
    engine::types::{
        BufferRef, InternalTrackingTap, NodeAllocation, TrackVoiceContext, ValidationError,
    },
    graph::{
        AudioBuffer, AudioBufferPool, DataValue, DenseNodeId, GraphNode, NodeId,
        RenderExecutionUnit, Transport, context::MAX_NODE_PARAMS, node::NodeDefinition,
    },
    routing::ResolvedSendRouting,
};

const DEFAULT_LINK_BPM: f64 = 120.0;
const DEFAULT_SAMPLE_VALUE: f32 = 0.0;
const DEFAULT_BEAT_ERROR: f64 = 0.0;
const DEFAULT_CLOCK_BEATS: f64 = 0.0;
const DEFAULT_MTC_FRAMES: f64 = 0.0;
const DEFAULT_PROCESS_US: u32 = 0;

const EMBEDDED_BUILD: bool = cfg!(any(target_os = "none", feature = "embedded-dsp"));
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
const EMBEDDED_NO_TEST: bool = cfg!(any(
    target_os = "none",
    all(feature = "embedded-dsp", not(test))
));

const CAP_MEDIUM: usize = if EMBEDDED_BUILD { 128 } else { 512 };
const CAP_SMALL: usize = if EMBEDDED_BUILD { 64 } else { 256 };
const CAP_TINY: usize = if EMBEDDED_BUILD { 64 } else { 128 };
const CAP_MINI: usize = if EMBEDDED_BUILD { 32 } else { 64 };
const CAP_MICRO: usize = 16;

/// Default capacity for real-time garbage collection queues (`node_gc_queue`,
/// `custom_msg_gc_queue`, `arranger_gc_queue`).
pub const DEFAULT_GC_QUEUE_CAPACITY: usize = if EMBEDDED_BUILD { 16 } else { 256 };

/// Per-node automation port map: `(curve_index, optional_param_id, buffer_slot)`.
///
/// Indexed by dense node ID. `None` entries indicate nodes with no automation.
pub type NodeAutomationPortsMap = Vec<Option<Vec<(usize, Option<u32>, usize)>>>;

/// Pre-allocated per-dense-node universal bypass tracking state (`0` RT heap allocations).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct NodeBypassEntry {
    /// Owning [`NodeId`] used to prevent stale bypass inheritance across slot reuse.
    pub owner: NodeId,
    /// Explicit host/script bypass flag for nodes without latency-preserving internal bypass.
    pub bypassed: bool,
    /// Whether this node instance has already processed at least one audio block.
    pub rendered_once: bool,
}

/// Resolved per-port equal-power crossfade or click-free fade-in active during a 5 ms topology hot-swap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActivePortCrossfade {
    /// Dense ID of the target node whose input port was rewired.
    pub target_dense: DenseNodeId,
    /// Input port index on `target_dense`.
    pub target_port: usize,
    /// Output buffer index of the outgoing source port when acyclic, or `None` when cycle-rejected (fade-in only).
    pub old_buf_idx: Option<usize>,
}

/// Pending click-free port fade-in descriptor for rewired ports whose `old_src -> target` edge was rejected for cycle safety.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingPortFadeIn {
    /// Dense ID of the target node whose input port was rewired.
    pub target_dense: DenseNodeId,
    /// Input port index on `target_dense`.
    pub target_port: usize,
}

/// Central mutable state of the real-time audio processing thread.
///
/// Owns the full graph of processing nodes, their buffer allocations,
/// transport state, parameter overrides, and all scratch storage used
/// during a single `process()` invocation.  Fields are deliberately
/// public so that the engine's execution, allocation, and routing
/// sub-modules can operate on them without accessor overhead.
#[derive(Debug)]
pub struct AudioThreadState {
    pub nodes: Vec<Option<Box<dyn GraphNode>>>,
    pub node_id_to_dense: HashMap<NodeId, DenseNodeId>,
    pub dense_to_id: Vec<NodeId>,
    pub pending_nodes: HashMap<NodeId, Box<dyn GraphNode>>,
    pub topology_execution_order: Vec<Vec<RenderExecutionUnit>>,
    pub topology_wires: Vec<RenderWire>,
    pub topology_modulations: Vec<crate::graph::patch::ModulationBinding>,

    pub buffers: Vec<Option<DataValue>>,
    pub midi_buffers: Vec<Option<DataValue>>,
    pub control_vars: Vec<Option<DataValue>>,

    pub shared_empty_buffer: DataValue,

    pub node_definitions: Vec<Option<NodeDefinition>>,
    pub node_allocations: Vec<Option<NodeAllocation>>,

    pub input_delays: Vec<Option<HashMap<usize, Option<DelayLine>>>>,
    pub input_delay_frames: Vec<Option<HashMap<usize, u32>>>,

    pub feedback_buffer_indices: Vec<usize>,
    pub feedback_storage: HashMap<usize, DataValue>,
    pub active_routing_back_edges: hashbrown::HashSet<(usize, usize)>,
    pub track_feedback_buffers: HashMap<(usize, usize), crate::graph::DataValue>,

    pub master_output_node: Option<DenseNodeId>,
    pub pending_master_output_node: Option<crate::graph::NodeId>,
    pub pool: AudioBufferPool,
    pub parameter_registry: Arc<Vec<crate::data_model::arranger::ParameterId>>,
    pub command_scratch: Vec<(NodeId, Vec<crate::events::TimedMidiEvent>)>,
    /// Pre-allocated single-event MIDI injection scratch (`0` heap allocations on `note_on`/`note_off`).
    pub single_midi_scratch: Vec<(NodeId, crate::events::TimedMidiEvent)>,
    pub midi_mappings: HashMap<crate::events::MidiBinding, Vec<MidiParameterMapping>>,

    pub hardware_channels: usize,
    pub buffer_ref_counts: Vec<usize>,
    pub transport: Transport,
    pub transport_beat_error: f64,
    /// Exact Q63.64 shadow beat accumulator synchronized with `transport.position` (`0` soft-float).
    #[doc(hidden)]
    pub transport_beat_q64: i128,
    /// Bit pattern of `transport.position` when `transport_beat_q64` was last synchronized.
    #[doc(hidden)]
    pub last_synced_transport_pos_bits: u64,
    pub link_sync: crate::link_sync::LinkTransportSync,
    pub sample_rate: f64,
    pub last_output_samples: Vec<f32>,
    /// Remaining frames in the raised-cosine declick fadeout triggered when `master_output_node`
    /// transitions `Some -> None` (preset switch, clear-graph, or master despawn).
    pub(crate) master_disconnect_fade_remaining: usize,
    /// Total frames for the master-disconnect declick fadeout (`~2 ms` at active `sample_rate`).
    pub(crate) master_disconnect_fade_total: usize,

    #[cfg(feature = "std")]
    pub monitor_sender: Option<Sender<MonitorMessage>>,
    /// Per-node parameter override flags indexed by node-local param index.
    /// When `true`, automation for that parameter is suppressed (e.g. user is dragging a knob).
    pub parameter_overrides: Vec<[bool; MAX_NODE_PARAMS]>,
    #[cfg(feature = "std")]
    pub midi_monitor: Option<Sender<crate::events::TimedMidiEvent>>,
    pub realtime_safety_checks: bool,
    pub max_global_voices: usize,
    pub midi_clock_sync: crate::events::MidiClockSync,
    pub midi_clock_slave_enabled: bool,
    pub midi_clock_sample_cursor: u64,
    pub midi_learn_state: crate::midi_learn::MidiLearnState,
    pub pending_rebuild: bool,
    pub pdc_scratch: Vec<f32>,
    pub input_refs_scratch: Vec<BufferRef>,
    pub status_queue: Option<Arc<crate::queues::StatusQueue>>,
    pub ipc_status_queue: Option<Arc<crossbeam_queue::ArrayQueue<crate::commands::IpcStatus>>>,
    pub ipc_command_queue: Option<Arc<crossbeam_queue::ArrayQueue<crate::commands::IpcCommand>>>,
    pub undo_queue: Option<Arc<crate::queues::UndoQueue>>,
    pub pin_buffer_map_scratch: Vec<Option<HashMap<(bool, usize), BufferRef>>>,
    pub last_validation_errors: Vec<ValidationError>,
    pub path_latency_scratch: Vec<Option<u32>>,
    pub latency_samples_cached: Vec<u32>,
    pub incoming_wires_scratch: Vec<Option<Vec<crate::commands::RenderWire>>>,
    pub node_latencies_scratch: HashMap<NodeId, u32>,
    pub ordered_dense_ids_scratch: Vec<DenseNodeId>,

    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    pub thread_pool: crate::engine::AudioThreadPool,
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    pub tasks_scratch: Vec<ParallelTask>,
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    pub chains_scratch: Vec<Vec<DenseNodeId>>,
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    pub automation_to_inject_scratch: Vec<(usize, crate::graph::AutomationBuffer)>,
    #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
    pub parameter_automation_scratch: Vec<(
        crate::data_model::ParameterId,
        crate::graph::AutomationBuffer,
    )>,
    pub hardware_input: Option<AudioBuffer>,
    pub hardware_routing: crate::engine::jack_pipewire::HardwareRoutingMap,
    #[cfg(feature = "all_modules")]
    pub arranger: crate::modules::arranger::ArrangerNode,
    pub faulty_nodes: Vec<bool>,
    pub active_nodes: Option<Vec<bool>>,
    pub subsystem_mask: crate::graph::RenderSubsystemMask,
    pub bounce_target_node: Option<NodeId>,
    pub parallel_enabled: bool,
    pub tracking_taps: Vec<Option<Vec<InternalTrackingTap>>>,
    /// Pre-calculated map of curves per node to avoid searching every block.
    pub node_automation_ports: NodeAutomationPortsMap,
    /// Per-node automation mappings: `(node_local_param_idx, curve_idx)`.
    /// Local indices are resolved once during `ensure_allocations`, never in the hot path.
    pub node_parameter_automations: Vec<Option<Vec<(u32, usize)>>>,
    /// Scratch storage for automation buffers to avoid reallocation.
    pub automation_buffers_scratch: Vec<Option<crate::graph::AutomationBuffer>>,

    /// Scratch storage for recorded MIDI events to avoid allocation in audio thread.
    pub recorded_scratch: Vec<(NodeId, f64, crate::events::TimedMidiEvent)>,
    /// Scratch storage for all MIDI events to avoid allocation in audio thread.
    pub all_midi_scratch: Vec<crate::events::TimedMidiEvent>,
    /// Scratch storage for track polyphony to avoid allocation.
    pub active_voices_nodes_scratch: Vec<DenseNodeId>,
    pub active_voices_offsets_scratch: Vec<usize>,
    /// Per-node modulation mappings.
    pub node_modulations: Vec<Option<Vec<crate::graph::CompiledNodeModulation>>>,
    pub master_resample_buffer: Option<AudioBuffer>,
    pub track_input_routings: HashMap<usize, crate::track::TrackInputRouting>,
    pub track_output_nodes: HashMap<usize, NodeId>,
    /// Pre-resolved dense node IDs for the first `DEFAULT_ENGINE_TELEMETRY_TRACKS` tracks (`0` RT `HashMap` lookups).
    pub track_output_dense_ids:
        [Option<DenseNodeId>; crate::telemetry::DEFAULT_ENGINE_TELEMETRY_TRACKS],
    /// Exclusive upper bound (`0..=DEFAULT_ENGINE_TELEMETRY_TRACKS`) of populated slots in `track_output_dense_ids`.
    pub active_telemetry_track_limit: usize,
    pub track_pre_fader_nodes: HashMap<usize, NodeId>,
    pub track_output_routings: HashMap<usize, crate::track::TrackOutputRouting>,
    pub track_first_fx_nodes: HashMap<usize, NodeId>,
    /// Pre-resolved fader parameter indices per dense node ID (`0` string probes on RT).
    pub node_fader_param_indices: Vec<Option<crate::routing::FaderParamIndices>>,
    /// Cached declared parameter count per dense node ID (resolved on spawn, `0` RT allocs).
    pub node_param_counts: Vec<u8>,
    /// Reverse lookup: `NodeId` → `TrackId` for O(1) send target resolution.
    /// Combines both `track_first_fx_nodes` and `track_output_nodes` reverse maps.
    pub node_to_track_id: HashMap<NodeId, usize>,
    pub track_sends: HashMap<usize, Vec<ResolvedSendRouting>>,
    pub scratch_sends: Vec<ResolvedSendRouting>,
    pub track_vca_groups: HashMap<usize, usize>,
    pub vca_groups: HashMap<usize, crate::track::VcaGroup>,
    pub track_voices: HashMap<usize, Vec<TrackVoiceContext>>,
    pub track_frozen_states: HashMap<usize, bool>,
    pub track_frozen_caches: HashMap<usize, Arc<Vec<f32>>>,
    pub track_active_takes: HashMap<usize, usize>,
    /// Unified event queue for the current processing block.
    pub unified_event_queue: crate::events::UnifiedEventQueue,
    /// Scratch storage for event-generated parameter buffers.
    /// Holds pool-allocated step-function slices built from `ParamChange` events.
    /// Recycled at the end of each node's processing to avoid hot-path allocation.
    pub event_param_bufs: [Option<AudioBuffer>; MAX_NODE_PARAMS],
    /// GC queue for custom messages to avoid deallocation on audio thread.
    pub custom_msg_gc_queue:
        Option<Arc<crossbeam_queue::ArrayQueue<Arc<dyn crate::graph::CustomGraphMessage>>>>,
    pub node_gc_queue: Option<Arc<crossbeam_queue::ArrayQueue<Box<dyn GraphNode>>>>,
    pub arranger_gc_queue:
        Option<Arc<crossbeam_queue::ArrayQueue<Box<crate::data_model::arranger::ArrangerState>>>>,
    /// Off-RT GC queue for retired [`crate::plan_builder::CompiledTopologyPlan`] allocations.
    pub plan_gc_queue:
        Option<Arc<crossbeam_queue::ArrayQueue<Box<crate::plan_builder::CompiledTopologyPlan>>>>,
    /// Off-RT GC queue for displaced PDC [`DelayLine`] allocations.
    pub delay_gc_queue: Option<Arc<crossbeam_queue::ArrayQueue<DelayLine>>>,
    /// Off-RT GC queue for displaced automation curve vectors.
    pub automation_gc_queue:
        Option<Arc<crossbeam_queue::ArrayQueue<Vec<crate::data_model::arranger::AutomationCurve>>>>,
    /// Generation identifier of the most recently applied compiled topology plan.
    pub plan_generation: u64,
    /// Consolidated lock-free triple-buffer telemetry, audible-playhead, and decay hub.
    pub(crate) telemetry_hub: crate::engine::execution::buffers::EngineTelemetryHub,
    #[cfg(feature = "jit")]
    pub jit_chains:
        HashMap<Vec<DenseNodeId>, alloc::boxed::Box<crate::jit::jit_compiler::JitChain>>,
    #[cfg(all(feature = "jit", feature = "std"))]
    pub async_jit: crate::jit::async_compiler::AsyncJitCompiler,
    /// Counter of consecutive silent samples for each node to support auto-suspend.
    pub node_silent_samples: Vec<usize>,
    /// Optional AOT process function pointer.
    #[cfg(feature = "aot-exports")]
    pub aot_process: Option<
        unsafe extern "C" fn(
            *const f32,
            *mut f32,
            usize,
            *mut AudioBufferPool,
            *const crate::graph::ProcessContext,
        ),
    >,
    pub last_clock_beats: f64,
    pub last_mtc_frames: f64,
    /// Exact Q63.64 shadow clock beat position synchronized with `last_clock_beats`.
    #[doc(hidden)]
    pub last_clock_beats_q64: i128,
    /// Bit pattern of `last_clock_beats` when `last_clock_beats_q64` was last synchronized.
    #[doc(hidden)]
    pub last_synced_clock_bits: u64,
    /// Exact Q63.64 shadow MTC quarter-frame position synchronized with `last_mtc_frames`.
    #[doc(hidden)]
    pub last_mtc_frames_q64: i128,
    /// Bit pattern of `last_mtc_frames` when `last_mtc_frames_q64` was last synchronized.
    #[doc(hidden)]
    pub last_synced_mtc_bits: u64,
    /// Duration of the last process block in microseconds.
    pub last_process_duration_us: u32,
    /// Number of frames processed in the last block (for scaling duration when buffer size changes).
    pub last_process_frames: usize,
    /// Whether DSP auto-bypass (load shedding) is currently active.
    pub auto_bypass_active: bool,
    pub node_bypass_fades: Vec<f32>,
    /// Pre-allocated per-dense-node universal bypass state updated by `SetNodeBypass` / `"bypass"`.
    pub node_bypass_entries: Vec<NodeBypassEntry>,
    /// Universal Bitwig-style modulation matrix evaluated with zero allocations per block.
    pub modulation_matrix: crate::modulation::matrix::ModulationMatrix,
    /// Indexed real-time modulation runtime (16 LFOs, 16 MSEGs, 16 followers, 16 randoms, base values).
    pub modulation_runtime: crate::engine::modulation_runtime::ModulationRuntime,
    /// 16 Macro knob values in `[0.0, 1.0]` driving `ModSourceId::Macro`.
    pub modulation_macros: [f32; 16],
    /// Latest block's 60 FPS modulation ring telemetry (zero-allocation fixed array).
    pub last_modulation_telemetry: [crate::modulation::ModArcTelemetry; 16],
    /// Number of active telemetry entries in `last_modulation_telemetry`.
    pub last_modulation_count: usize,
    /// Global default automation recording mode (`Read`, `Touch`, `Latch`, `Write`).
    pub global_automation_mode: crate::data_model::AutomationMode,
    /// Optional per-node automation mode overrides indexed by `DenseNodeId`.
    pub node_automation_modes: Vec<Option<crate::data_model::AutomationMode>>,
    /// Per-node, per-parameter live automation gesture and latch state.
    pub param_automation_states: Vec<[crate::data_model::ParamAutomationState; MAX_NODE_PARAMS]>,
    /// Lock-free SPSC ring buffer capturing recorded automation points on RT.
    pub automation_recorder: crate::data_model::AutomationRecorder,
    /// 20-channel hardware output routing matrix (`Master 1/2`, `Cue 3/4`, `Stems 5..20`).
    pub output_matrix: crate::routing::MultiChannelOutputMatrix,
    /// Number of full graph topology rebuilds (`ensure_allocations(_, true)`) executed.
    pub topology_rebuild_count: u64,
    /// Whether at least one audio block has been rendered since construction.
    pub has_rendered_audio: bool,
    /// Wires from the last committed topology build (used to detect hot-swap rewirings).
    pub committed_topology_wires: Vec<RenderWire>,
    /// Master output node from the last committed topology build.
    pub committed_master_output_node: Option<DenseNodeId>,
    /// Shadow wires kept alive during a 5 ms hot-swap crossfade to feed outgoing FX nodes.
    pub shadow_crossfade_wires: Vec<RenderWire>,
    /// Pending port crossfade descriptors `(target_dense, target_port, old_src_dense, old_src_port, new_src_dense, new_src_port)`.
    pub pending_port_crossfades: Vec<(DenseNodeId, usize, DenseNodeId, usize, DenseNodeId, usize)>,
    /// Pending port fade-in descriptors for rewired ports whose outgoing source edge would close a graph cycle.
    pub pending_port_fade_ins: Vec<PendingPortFadeIn>,
    /// Active resolved port crossfades and cycle-safe port fade-ins.
    pub active_port_crossfades: Vec<ActivePortCrossfade>,
    /// Old master output buffer index when `master_output_node` itself changes during hot-swap.
    pub active_master_crossfade_old_buf: Option<usize>,
    /// Current sample offset in the 5 ms equal-power topology hot-swap crossfade.
    pub topology_crossfade_pos: usize,
    /// Sub-block starting sample offset in the 5 ms topology hot-swap crossfade.
    pub topology_crossfade_subblock_pos: usize,
    /// Total samples in the 5 ms equal-power topology hot-swap crossfade (`0.005 * sample_rate`).
    pub topology_crossfade_total_samples: usize,
    /// Pre-allocated empty time-signature map swapped during sub-block execution to avoid `Arc::clone`.
    pub empty_time_sig_map: Option<Arc<Vec<(f64, u16, u16)>>>,
    /// Pre-allocated scratch buffers for zero-allocation RT subsystem reachability pruning.
    pub active_nodes_scratch: Vec<bool>,
    pub has_outgoing_scratch: Vec<bool>,
    pub implicit_wires_scratch: Vec<crate::graph::Wire>,
    /// Pre-indexed dense IDs of `VideoOutNode` instances rebuilt in `ensure_allocations`.
    pub video_sink_nodes: Vec<DenseNodeId>,
    /// Whether `video_sink_nodes` matches the current `nodes` table (`video_sink_scanned_len == nodes.len()`).
    pub video_sink_index_valid: bool,
    /// Length of `self.nodes` when `video_sink_nodes` was last populated.
    pub video_sink_scanned_len: usize,
    /// Most recent zero-allocation graph execution and sink-queue health snapshot.
    pub last_graph_telemetry: crate::graph::GraphTelemetry,
    /// Lock-free SPSC deferred-drop producer allowing Core 1 / RT to retire heap items in O(1)
    /// without invoking the global allocator's `dealloc` lock on the audio thread.
    pub deferred_drop_producer: crate::deferred_drop::DeferredDropProducer,
    /// Companion SPSC deferred-drop consumer (either drained via [`Self::drain_deferred_drops`]
    /// or transferred to Core 0 / a background collector via [`Self::take_deferred_drop_consumer`]).
    pub deferred_drop_consumer: Option<crate::deferred_drop::DeferredDropConsumer>,
    /// Pre-allocated forward-adjacency scratch for zero-allocation feedback PDC DFS.
    pub(crate) feedback_adj_scratch: Vec<Vec<DenseNodeId>>,
    /// Pre-allocated explicit DFS stack `(node, latency, depth)` for feedback PDC.
    pub(crate) feedback_dfs_stack_scratch: Vec<(DenseNodeId, u32, usize)>,
    /// Pre-allocated per-node best-latency memo table for feedback PDC.
    pub(crate) feedback_best_lat_scratch: Vec<Option<u32>>,
    /// Pre-allocated visited table for iterative cycle-safety reachability checks during topology crossfade setup.
    pub(crate) crossfade_visited_scratch: Vec<bool>,
    /// Multi-wire MIDI fan-in merge descriptors populated during `ensure_allocations(_, true)`.
    pub midi_fanin_routes: Vec<crate::engine::routing::MultiMidiFanIn>,
    /// Cross-block deferred MIDI events `(midi_buf_idx, shifted_event)` for `timing >= frames`.
    pub(crate) deferred_midi_events: Vec<(usize, crate::events::TimedMidiEvent)>,
    /// Active sub-block frame count during `execute_node_processing` (`0` outside render).
    pub(crate) current_subblock_frames: usize,
    /// True when the active sub-block reaches `total_frames` of the current `process()` call.
    pub(crate) current_subblock_is_final: bool,
}

impl AudioThreadState {
    /// Maximum number of simultaneous output routing destinations.
    pub const MAX_OUTPUT_ROUTES: usize = 64;

    /// Creates a new `AudioThreadState` sized for full DAW / studio workloads.
    #[must_use]
    pub fn new(hardware_channels: usize, sample_rate: f64) -> Self {
        Self::new_internal(hardware_channels, sample_rate, false)
    }

    /// Creates a compact, single-threaded `AudioThreadState` for embedded game voices,
    /// multi-voice synths, and WASM hosts: spawns zero internal worker threads
    /// (`parallel_enabled = false`), uses [`crate::buffer_pool::BufferPoolProfile::EmbeddedVoice`]
    /// (`~250 KiB` vs `~150 MiB` desktop / `~18 MiB` `wasm32`), and skips unused multi-thread GC
    /// queues and cycle-trace pre-warming.
    #[must_use]
    pub fn new_embedded_single_threaded(hardware_channels: usize, sample_rate: f64) -> Self {
        Self::new_internal(hardware_channels, sample_rate, true)
    }

    fn new_internal(
        hardware_channels: usize,
        sample_rate: f64,
        embedded_single_threaded: bool,
    ) -> Self {
        #[cfg(feature = "std")]
        const EMBEDDED_PDC_SCRATCH_CAP: usize = 1024;
        let compact = EMBEDDED_BUILD || embedded_single_threaded;
        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        if !EMBEDDED_NO_TEST && !embedded_single_threaded {
            Self::prewarm_worker_thread();
        }

        let (deferred_drop_producer, deferred_drop_consumer) =
            crate::deferred_drop::deferred_drop_ring(
                crate::deferred_drop::DEFAULT_DEFERRED_DROP_CAPACITY,
            );

        if !compact {
            crate::cycle_trace::prewarm();
        }
        let pool = if embedded_single_threaded {
            AudioBufferPool::new_with_profile(crate::buffer_pool::BufferPoolProfile::EmbeddedVoice)
        } else {
            AudioBufferPool::new()
        };
        Self {
            nodes: Vec::with_capacity(CAP_SMALL),
            node_id_to_dense: HashMap::with_capacity(CAP_SMALL),
            dense_to_id: Vec::with_capacity(CAP_SMALL),
            pending_nodes: HashMap::with_capacity(CAP_MINI),
            hardware_channels,
            #[cfg(feature = "std")]
            monitor_sender: None,
            topology_execution_order: Vec::with_capacity(CAP_MINI),
            topology_wires: Vec::with_capacity(CAP_MEDIUM),
            topology_modulations: Vec::with_capacity(CAP_TINY),
            buffers: Vec::with_capacity(CAP_MEDIUM),
            midi_buffers: Vec::with_capacity(CAP_MEDIUM),
            control_vars: Vec::with_capacity(CAP_MEDIUM),
            node_definitions: Vec::with_capacity(CAP_SMALL),
            node_allocations: Vec::with_capacity(CAP_SMALL),
            input_delays: Vec::with_capacity(CAP_SMALL),
            input_delay_frames: Vec::with_capacity(CAP_SMALL),
            feedback_buffer_indices: Vec::with_capacity(CAP_MINI),
            feedback_storage: HashMap::with_capacity(CAP_MINI),
            active_routing_back_edges: hashbrown::HashSet::with_capacity(CAP_MINI),
            track_feedback_buffers: HashMap::with_capacity(CAP_MINI),
            master_output_node: None,
            pending_master_output_node: None,
            pool,
            command_scratch: Vec::with_capacity(CAP_TINY),
            single_midi_scratch: Vec::with_capacity(CAP_SMALL),
            midi_mappings: HashMap::with_capacity(CAP_TINY),
            buffer_ref_counts: Vec::with_capacity(CAP_MEDIUM),
            transport: Transport::default(),
            transport_beat_error: DEFAULT_BEAT_ERROR,
            transport_beat_q64: 0,
            last_synced_transport_pos_bits: 0,
            link_sync: crate::link_sync::LinkTransportSync::new(DEFAULT_LINK_BPM),
            sample_rate,
            last_output_samples: vec![DEFAULT_SAMPLE_VALUE; hardware_channels],
            master_disconnect_fade_remaining: 0,
            master_disconnect_fade_total: ((sample_rate * 0.002) as usize).max(32),
            shared_empty_buffer: DataValue::Audio(AudioBuffer::empty()),
            parameter_overrides: Vec::with_capacity(CAP_SMALL),
            #[cfg(feature = "std")]
            midi_monitor: None,
            realtime_safety_checks: true,
            max_global_voices: crate::constants::MAX_GLOBAL_VOICES,
            midi_clock_sync: crate::events::MidiClockSync::new(),
            midi_clock_slave_enabled: false,
            midi_clock_sample_cursor: 0,
            midi_learn_state: crate::midi_learn::MidiLearnState::new(),
            pending_rebuild: true, // Start with rebuild to ensure initial state
            #[cfg(feature = "std")]
            pdc_scratch: Vec::with_capacity(if embedded_single_threaded {
                EMBEDDED_PDC_SCRATCH_CAP
            } else {
                crate::buffer_pool::MAX_FRAMES * crate::buffer_pool::MAX_CHANNELS
            }),
            #[cfg(not(feature = "std"))]
            pdc_scratch: Vec::with_capacity(CAP_MICRO),
            input_refs_scratch: Vec::with_capacity(CAP_TINY),
            #[cfg(feature = "std")]
            recorded_scratch: Vec::with_capacity(CAP_TINY),
            #[cfg(not(feature = "std"))]
            recorded_scratch: Vec::with_capacity(CAP_MICRO),
            #[cfg(feature = "std")]
            all_midi_scratch: Vec::with_capacity(CAP_TINY),
            #[cfg(not(feature = "std"))]
            all_midi_scratch: Vec::with_capacity(CAP_MICRO),
            #[cfg(feature = "std")]
            active_voices_nodes_scratch: Vec::with_capacity(CAP_SMALL),
            #[cfg(not(feature = "std"))]
            active_voices_nodes_scratch: Vec::with_capacity(CAP_MICRO),
            active_voices_offsets_scratch: Vec::with_capacity(CAP_MINI),
            status_queue: None,
            ipc_status_queue: None,
            ipc_command_queue: None,
            undo_queue: None,
            pin_buffer_map_scratch: Vec::with_capacity(CAP_TINY),
            last_validation_errors: Vec::with_capacity(CAP_MICRO),
            path_latency_scratch: Vec::with_capacity(CAP_SMALL),
            latency_samples_cached: Vec::with_capacity(CAP_SMALL),
            incoming_wires_scratch: Vec::with_capacity(CAP_SMALL),
            node_latencies_scratch: HashMap::with_capacity(CAP_SMALL),
            ordered_dense_ids_scratch: Vec::with_capacity(CAP_SMALL),
            parameter_registry: Arc::new(Vec::new()),
            hardware_input: None,
            hardware_routing: crate::engine::jack_pipewire::HardwareRoutingMap::new(),
            #[cfg(feature = "all_modules")]
            arranger: crate::modules::arranger::ArrangerNode::default(),
            faulty_nodes: Vec::with_capacity(CAP_SMALL),
            active_nodes: None,
            subsystem_mask: crate::graph::RenderSubsystemMask::LIVE_ALL,
            bounce_target_node: None,
            parallel_enabled: !embedded_single_threaded,
            tracking_taps: Vec::with_capacity(CAP_SMALL),
            node_automation_ports: Vec::with_capacity(CAP_SMALL),
            node_parameter_automations: Vec::with_capacity(CAP_SMALL),
            automation_buffers_scratch: Vec::with_capacity(CAP_TINY),
            node_modulations: Vec::with_capacity(CAP_SMALL),
            #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
            thread_pool: if EMBEDDED_NO_TEST || embedded_single_threaded {
                crate::engine::AudioThreadPool::new(0)
            } else {
                crate::engine::AudioThreadPool::default()
            },
            #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
            tasks_scratch: Vec::with_capacity(if embedded_single_threaded { 0 } else { 128 }),
            #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
            chains_scratch: Vec::with_capacity(if embedded_single_threaded { 0 } else { 16 }),
            #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
            automation_to_inject_scratch: Vec::with_capacity(if embedded_single_threaded {
                0
            } else {
                16
            }),
            #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
            parameter_automation_scratch: Vec::with_capacity(if embedded_single_threaded {
                0
            } else {
                16
            }),
            master_resample_buffer: None,
            track_input_routings: HashMap::new(),
            track_output_nodes: HashMap::new(),
            track_output_dense_ids: [None; crate::telemetry::DEFAULT_ENGINE_TELEMETRY_TRACKS],
            active_telemetry_track_limit: 0,
            track_pre_fader_nodes: HashMap::new(),
            track_output_routings: HashMap::new(),
            track_first_fx_nodes: HashMap::new(),
            node_fader_param_indices: Vec::with_capacity(CAP_SMALL),
            node_param_counts: Vec::with_capacity(CAP_SMALL),
            node_to_track_id: HashMap::new(),
            track_sends: HashMap::new(),
            scratch_sends: Vec::with_capacity(16),
            track_vca_groups: HashMap::new(),
            vca_groups: HashMap::new(),
            track_voices: HashMap::new(),
            track_frozen_states: HashMap::new(),
            track_frozen_caches: HashMap::new(),
            track_active_takes: HashMap::new(),
            unified_event_queue: crate::events::UnifiedEventQueue::new(),
            event_param_bufs: core::array::from_fn(|_i| None),
            custom_msg_gc_queue: None,
            node_gc_queue: None,
            arranger_gc_queue: None,
            plan_gc_queue: if compact {
                None
            } else {
                Some(Arc::new(crossbeam_queue::ArrayQueue::new(
                    crate::plan_builder::DEFAULT_PLAN_GC_QUEUE_CAPACITY,
                )))
            },
            delay_gc_queue: if compact {
                None
            } else {
                Some(Arc::new(crossbeam_queue::ArrayQueue::new(
                    crate::plan_builder::DEFAULT_DELAY_GC_QUEUE_CAPACITY,
                )))
            },
            automation_gc_queue: if compact {
                None
            } else {
                Some(Arc::new(crossbeam_queue::ArrayQueue::new(
                    DEFAULT_GC_QUEUE_CAPACITY,
                )))
            },
            plan_generation: 0,
            telemetry_hub: if compact {
                crate::engine::execution::buffers::EngineTelemetryHub::new_lazy(
                    crate::fast_math::sample_rate_f32(sample_rate),
                )
            } else {
                crate::engine::execution::buffers::EngineTelemetryHub::new(
                    crate::fast_math::sample_rate_f32(sample_rate),
                )
            },
            #[cfg(feature = "jit")]
            jit_chains: HashMap::with_capacity(64),
            #[cfg(all(feature = "jit", feature = "std"))]
            async_jit: crate::jit::async_compiler::AsyncJitCompiler::new(),
            node_silent_samples: Vec::with_capacity(CAP_SMALL),
            #[cfg(feature = "aot-exports")]
            aot_process: None,
            last_clock_beats: DEFAULT_CLOCK_BEATS,
            last_mtc_frames: DEFAULT_MTC_FRAMES,
            last_clock_beats_q64: 0,
            last_synced_clock_bits: 0,
            last_mtc_frames_q64: 0,
            last_synced_mtc_bits: 0,
            last_process_duration_us: DEFAULT_PROCESS_US,
            last_process_frames: 0,
            auto_bypass_active: false,
            node_bypass_fades: Vec::with_capacity(CAP_SMALL),
            node_bypass_entries: Vec::with_capacity(CAP_SMALL),
            modulation_matrix: crate::modulation::matrix::ModulationMatrix::new(),
            modulation_runtime: crate::engine::modulation_runtime::ModulationRuntime::new(),
            modulation_macros: [0.0; 16],
            last_modulation_telemetry: [crate::modulation::ModArcTelemetry {
                node_id: 0,
                param_index: 0,
                base_value: 0.0,
                current_value: 0.0,
                min_bound: 0.0,
                max_bound: 0.0,
            }; 16],
            last_modulation_count: 0,
            global_automation_mode: crate::data_model::AutomationMode::Read,
            node_automation_modes: if EMBEDDED_BUILD {
                Vec::new()
            } else {
                Vec::with_capacity(CAP_SMALL)
            },
            param_automation_states: if EMBEDDED_BUILD {
                Vec::new()
            } else {
                Vec::with_capacity(CAP_SMALL)
            },
            automation_recorder: if EMBEDDED_BUILD {
                crate::data_model::AutomationRecorder::new(CAP_MICRO)
            } else {
                crate::data_model::AutomationRecorder::default()
            },
            output_matrix: crate::routing::MultiChannelOutputMatrix::new(),
            topology_rebuild_count: 0,
            has_rendered_audio: false,
            committed_topology_wires: if EMBEDDED_BUILD {
                Vec::new()
            } else {
                Vec::with_capacity(CAP_MEDIUM)
            },
            committed_master_output_node: None,
            shadow_crossfade_wires: Vec::new(),
            pending_port_crossfades: Vec::new(),
            pending_port_fade_ins: Vec::new(),
            active_port_crossfades: Vec::new(),
            active_master_crossfade_old_buf: None,
            topology_crossfade_pos: 0,
            topology_crossfade_subblock_pos: 0,
            topology_crossfade_total_samples: 0,
            empty_time_sig_map: Some(Arc::new(Vec::new())),
            active_nodes_scratch: Vec::with_capacity(CAP_SMALL),
            has_outgoing_scratch: Vec::with_capacity(CAP_SMALL),
            implicit_wires_scratch: Vec::with_capacity(CAP_MINI),
            video_sink_nodes: Vec::new(),
            video_sink_index_valid: false,
            video_sink_scanned_len: 0,
            last_graph_telemetry: crate::graph::GraphTelemetry::default(),
            deferred_drop_producer,
            deferred_drop_consumer: Some(deferred_drop_consumer),
            feedback_adj_scratch: Vec::with_capacity(CAP_SMALL),
            feedback_dfs_stack_scratch: Vec::with_capacity(CAP_MINI),
            feedback_best_lat_scratch: Vec::with_capacity(CAP_SMALL),
            crossfade_visited_scratch: Vec::with_capacity(CAP_SMALL),
            midi_fanin_routes: Vec::with_capacity(CAP_MICRO),
            deferred_midi_events: Vec::with_capacity(CAP_SMALL),
            current_subblock_frames: 0,
            current_subblock_is_final: true,
        }
    }

    /// Sets the monitor sender for standard environments.
    #[cfg(feature = "std")]
    #[must_use]
    pub fn with_monitor(mut self, monitor_sender: Sender<MonitorMessage>) -> Self {
        self.monitor_sender = Some(monitor_sender);
        self
    }

    /// Sets the MIDI monitor sender.
    #[cfg(feature = "std")]
    pub fn set_midi_monitor(&mut self, sender: Option<Sender<crate::events::TimedMidiEvent>>) {
        self.midi_monitor = sender;
    }

    /// Sets the IPC status and command queues for UI visualizer feedback.
    ///
    /// The status queue carries real-time updates (levels, waveform data, etc.)
    /// from the audio thread to the IPC layer. The command queue carries
    /// parameter changes and transport commands from the IPC layer into the
    /// audio thread.
    #[must_use]
    pub fn with_ipc_queues(
        mut self,
        status_queue: Arc<crossbeam_queue::ArrayQueue<crate::commands::IpcStatus>>,
        command_queue: Arc<crossbeam_queue::ArrayQueue<crate::commands::IpcCommand>>,
    ) -> Self {
        self.ipc_status_queue = Some(status_queue);
        self.ipc_command_queue = Some(command_queue);
        self
    }

    /// Drains all deferred garbage-collection queues from a non-real-time thread.
    pub fn drain_gc_queues(&self) {
        if let Some(gc_q) = &self.custom_msg_gc_queue {
            while gc_q.pop().is_some() {}
        }
        if let Some(gc_q) = &self.node_gc_queue {
            while gc_q.pop().is_some() {}
        }
        if let Some(gc_q) = &self.arranger_gc_queue {
            while gc_q.pop().is_some() {}
        }
        if let Some(gc_q) = &self.plan_gc_queue {
            while gc_q.pop().is_some() {}
        }
        if let Some(gc_q) = &self.delay_gc_queue {
            while gc_q.pop().is_some() {}
        }
        if let Some(gc_q) = &self.automation_gc_queue {
            while gc_q.pop().is_some() {}
        }
        if let Some(status_q) = &self.status_queue {
            status_q.drain_garbage();
        }
    }

    /// Transfers sole ownership of the lock-free [`crate::engine::DeferredDropConsumer`]
    /// to Core 0 or a host background collector thread.
    #[inline]
    #[must_use]
    pub const fn take_deferred_drop_consumer(
        &mut self,
    ) -> Option<crate::deferred_drop::DeferredDropConsumer> {
        self.deferred_drop_consumer.take()
    }

    /// Drains all retired heap items from the internal deferred-drop consumer (when not taken
    /// externally) plus all `ArrayQueue` GC queues from a non-real-time context.
    pub fn drain_deferred_drops(&mut self) -> usize {
        self.drain_gc_queues();
        self.deferred_drop_consumer
            .as_mut()
            .map_or(0, crate::deferred_drop::DeferredDropConsumer::drain)
    }

    /// Retires an owned value onto `deferred_drop_producer` without invoking `dealloc` on RT.
    #[inline]
    pub(crate) fn retire_deferred_drop<T: crate::deferred_drop::IntoDeferredDrop>(
        &mut self,
        value: T,
    ) {
        if let Some(item) = value.into_deferred_drop() {
            crate::engine::commands::push_deferred_drop_item(
                &mut self.deferred_drop_producer,
                self.deferred_drop_consumer.as_mut(),
                item,
            );
        }
    }
}

impl Drop for AudioThreadState {
    fn drop(&mut self) {
        self.drain_gc_queues();
        if let Some(cons) = &mut self.deferred_drop_consumer {
            cons.drain();
        }
        for v in self.buffers.drain(..).flatten() {
            v.recycle(&mut self.pool);
        }
        for v in self.midi_buffers.drain(..).flatten() {
            v.recycle(&mut self.pool);
        }
        for v in self.control_vars.drain(..).flatten() {
            v.recycle(&mut self.pool);
        }

        for (_, val) in self.feedback_storage.drain() {
            val.recycle(&mut self.pool);
        }

        for (_, val) in self.track_feedback_buffers.drain() {
            val.recycle(&mut self.pool);
        }

        let empty_buf = core::mem::take(&mut self.shared_empty_buffer);
        empty_buf.recycle(&mut self.pool);

        if let Some(buf) = self.hardware_input.take() {
            self.pool.return_audio_buffer(buf);
        }

        if let Some(buf) = self.master_resample_buffer.take() {
            self.pool.return_audio_buffer(buf);
        }

        for v in self.automation_buffers_scratch.drain(..).flatten() {
            v.recycle(&mut self.pool);
        }

        // Recycle event_param_bufs to prevent buffer pool leak (M4.2).
        for buf in &mut self.event_param_bufs {
            if let Some(b) = buf.take() {
                self.pool.return_audio_buffer(b);
            }
        }

        #[cfg(all(feature = "std", not(target_arch = "wasm32")))]
        for task in self.tasks_scratch.drain(..) {
            task.inputs.return_to_pool(&mut self.pool);
            if let Some(outputs) = task.outputs {
                outputs.return_to_pool(&mut self.pool);
            }
            for (_, buf) in task.automation_to_inject {
                buf.recycle(&mut self.pool);
            }
            for (_, buf) in task.parameter_automation {
                buf.recycle(&mut self.pool);
            }
        }
    }
}

impl AudioThreadState {
    /// Refreshes the pre-resolved dense node ID table for `0..DEFAULT_ENGINE_TELEMETRY_TRACKS`
    /// so real-time metering and output-matrix mixing perform zero `HashMap` lookups.
    pub(crate) fn refresh_track_output_dense_cache(&mut self) {
        self.track_output_dense_ids = [None; crate::telemetry::DEFAULT_ENGINE_TELEMETRY_TRACKS];
        let mut limit = 0usize;
        for (&track_id, &node_id) in &self.track_output_nodes {
            if track_id < crate::telemetry::DEFAULT_ENGINE_TELEMETRY_TRACKS
                && let Some(&dense_id) = self.node_id_to_dense.get(&node_id)
            {
                self.track_output_dense_ids[track_id] = Some(dense_id);
                if track_id + 1 > limit {
                    limit = track_id + 1;
                }
            }
        }
        self.active_telemetry_track_limit = limit;
    }

    /// Safely resolves a `NodeId` to its `DenseNodeId`, returning `None` if
    /// the node is not present in the mapping. Callers should handle `None`
    /// instead of silently falling back to dense ID 0 (a valid, different node).
    #[inline]
    pub(crate) fn resolve_dense_id(&self, id: NodeId) -> Option<DenseNodeId> {
        self.node_id_to_dense.get(&id).copied()
    }

    /// Returns a reference to the raw audio output of a node, or `None` if the
    /// node does not exist or has no audio output allocated.
    #[must_use]
    pub fn get_node_output(&self, node_id: NodeId, _pin: &str) -> Option<&[f32]> {
        let Some(dense_id) = self.resolve_dense_id(node_id) else {
            crate::logging::warn!("get_node_output: NodeId {node_id:?} not found");
            return None;
        };
        if let Some(alloc) = self
            .node_allocations
            .get(dense_id)
            .and_then(|o: &Option<NodeAllocation>| o.as_ref())
        {
            for out_ref in &alloc.outputs {
                if let BufferRef::Audio(idx) = *out_ref
                    && idx < self.buffers.len()
                    && let Some(Some(DataValue::Audio(buf))) = self.buffers.get(idx)
                {
                    return Some(buf.as_raw());
                }
            }
        }
        None
    }

    /// Evaluates the modulation matrix for `base_targets` with zero heap allocations.
    pub fn evaluate_modulation_arcs(
        &self,
        base_targets: &[(crate::modulation::matrix::ModTargetId, f32)],
        out_values: &mut [f32],
        out_telemetry: &mut [crate::modulation::matrix::ModArcTelemetry],
        lfo_val: f32,
        mseg_val: f32,
        macro_vals: &[f32; 16],
    ) -> usize {
        use crate::modulation::matrix::ModSourceId;
        self.modulation_matrix.evaluate_block_zero_alloc(
            base_targets,
            out_values,
            out_telemetry,
            |src| match src {
                ModSourceId::Lfo(_) => lfo_val,
                ModSourceId::Mseg(_) => mseg_val,
                ModSourceId::Macro(idx) => macro_vals.get(idx as usize).copied().unwrap_or(0.0),
                _ => 0.0,
            },
        )
    }

    /// Registers a target node parameter `(dense_node_id, param_name, min_val, max_val)` for
    /// automatic block-level modulation application, pre-resolving its parameter index off-RT.
    pub fn bind_modulation_target(
        &mut self,
        dense_node_id: DenseNodeId,
        param_name: &'static str,
        min_val: f32,
        max_val: f32,
    ) -> usize {
        let resolved_idx = self
            .nodes
            .get(dense_node_id)
            .and_then(Option::as_ref)
            .and_then(|node| {
                node.parameters()
                    .iter()
                    .position(|p| p.name.eq_ignore_ascii_case(param_name))
            })
            .map_or(0, |idx| idx as u32);
        if let Some(base_val) = self
            .nodes
            .get(dense_node_id)
            .and_then(Option::as_ref)
            .and_then(|node| node.get_parameter_fast(resolved_idx))
        {
            self.modulation_runtime
                .set_base_param_value(dense_node_id, resolved_idx, base_val);
        }
        self.modulation_runtime
            .bind_target(dense_node_id, resolved_idx, min_val, max_val)
    }

    /// Steps indexed modulators in `ModulationRuntime`, evaluates active `ModulationMatrix`
    /// routes around true unmodulated base parameter values, applies via `set_parameter_fast`,
    /// and updates `last_modulation_telemetry` for triple-buffer UI publishing.
    pub fn step_modulation_matrix_and_apply(
        &mut self,
        block_frames: usize,
        bpm: f32,
    ) -> &[crate::modulation::ModArcTelemetry] {
        let step_ctx = crate::engine::modulation_runtime::ModulationStepContext {
            block_frames,
            sample_rate_hz: crate::fast_math::f64_to_f32_soft_free(self.sample_rate),
            bpm,
            time_sig: self.transport.get_time_signature(self.transport.position),
        };
        let count = self.modulation_runtime.step_and_apply(
            &self.modulation_matrix,
            &self.modulation_macros,
            &mut self.nodes,
            step_ctx,
            &mut self.last_modulation_telemetry,
        );
        self.last_modulation_count = count;
        &self.last_modulation_telemetry[..count]
    }

    /// Returns the effective [`crate::data_model::AutomationMode`] for `dense_id`.
    #[inline]
    #[must_use]
    pub fn effective_automation_mode(
        &self,
        dense_id: DenseNodeId,
    ) -> crate::data_model::AutomationMode {
        self.node_automation_modes
            .get(dense_id)
            .and_then(|mode| *mode)
            .unwrap_or(self.global_automation_mode)
    }

    /// Transfers ownership of the lock-free recorded automation point consumer to the host/UI.
    #[must_use]
    pub const fn take_automation_recorder_consumer(
        &mut self,
    ) -> Option<crate::graph::SendConsumer<crate::data_model::RecordedAutomationPoint>> {
        self.automation_recorder.take_consumer()
    }

    /// Drains all recorded automation points queued in `automation_recorder`.
    #[must_use]
    pub fn drain_recorded_automation_points(
        &mut self,
    ) -> Vec<crate::data_model::RecordedAutomationPoint> {
        self.automation_recorder.drain_points()
    }

    /// Registers or clears the explicit pre-fader audio tap node for `track_id`.
    pub fn set_track_pre_fader_node(&mut self, track_id: usize, pre_fader_node: Option<NodeId>) {
        if let Some(node_id) = pre_fader_node {
            self.track_pre_fader_nodes.insert(track_id, node_id);
        } else {
            self.track_pre_fader_nodes.remove(&track_id);
        }
    }

    /// Mixes stereo track buffers into an interleaved 20-channel hardware output buffer.
    pub fn mix_multichannel_output_block(
        &self,
        track_blocks: &[(usize, &[f32], &[f32])],
        frames: usize,
        out_interleaved: &mut [f32],
    ) {
        self.output_matrix
            .mix_tracks_block(track_blocks, frames, out_interleaved);
    }

    /// Hot-swaps the engine sample rate and hardware channel count in place without
    /// dropping spawned `GraphNode`s, modulation routes, or transport state.
    pub fn hot_swap_sample_rate_and_channels(&mut self, new_sample_rate: f32, new_channels: usize) {
        const MASTER_DISCONNECT_FADE_SECS: f32 = 0.002;
        const MIN_MASTER_DISCONNECT_FADE_SAMPLES: usize = 32;
        let old_sr = crate::fast_math::f64_to_f32_soft_free(self.sample_rate);
        let new_sr = new_sample_rate.max(8_000.0);
        let clamped_sr = crate::fast_math::f32_to_f64_soft_free(new_sr);
        let clamped_ch = new_channels.clamp(1, 32);
        if old_sr > 0.0 && (old_sr - new_sr).abs() > 0.5 {
            let pos_q64 = crate::fast_math::f64_to_i128_q64_soft_free(self.transport.position);
            if pos_q64 != 0 && self.transport.bpm > 0.0 {
                self.transport.position_samples = crate::fast_math::beats_q64_to_samples_round(
                    pos_q64,
                    new_sr,
                    self.transport.bpm,
                );
            } else if self.transport.position_samples != 0 {
                let ratio_q64 =
                    crate::fast_math::ratio_f32_to_q64_soft_free(1, new_sr, 1.0, 1, old_sr);
                let prod_q64 =
                    i128::from(self.transport.position_samples).saturating_mul(ratio_q64);
                let half = crate::fast_math::Q64_ONE_I128 >> 1;
                let rounded = if prod_q64 >= 0 {
                    (prod_q64.saturating_add(half)) >> crate::fast_math::Q64_SHIFT
                } else {
                    -(((-prod_q64).saturating_add(half)) >> crate::fast_math::Q64_SHIFT)
                };
                self.transport.position_samples = rounded as i64;
            }
        }
        self.sample_rate = clamped_sr;
        self.telemetry_hub.set_sample_rate(new_sr);
        self.hardware_channels = clamped_ch;
        self.last_output_samples
            .resize(clamped_ch, DEFAULT_SAMPLE_VALUE);
        self.master_disconnect_fade_total = ((new_sr * MASTER_DISCONNECT_FADE_SECS) as usize)
            .max(MIN_MASTER_DISCONNECT_FADE_SAMPLES);
        self.master_disconnect_fade_remaining = 0;
        if self.topology_crossfade_total_samples > 0 {
            const TOPOLOGY_XFADE_SECS: f32 = 0.005;
            self.topology_crossfade_total_samples =
                ((TOPOLOGY_XFADE_SECS * new_sr) as usize).max(1);
        }
        if let Some(buf) = self.master_resample_buffer.take() {
            self.pool.return_audio_buffer(buf);
        }
        for node in self.nodes.iter_mut().flatten() {
            node.activate(clamped_sr, crate::buffer_pool::MAX_FRAMES);
        }
        for node in self.pending_nodes.values_mut() {
            node.activate(clamped_sr, crate::buffer_pool::MAX_FRAMES);
        }
    }

    /// Returns the number of full topology rebuilds (`ensure_allocations(_, true)`) executed.
    #[inline]
    #[must_use]
    pub const fn topology_rebuild_count(&self) -> u64 {
        self.topology_rebuild_count
    }

    /// Updates a live node's parameter target in place on the audio thread without triggering
    /// a graph rebuild or resetting oscillator/filter phases.
    pub fn set_parameter(
        &mut self,
        id: NodeId,
        name: impl Into<alloc::borrow::Cow<'static, str>>,
        val: f32,
    ) -> bool {
        let Some(&dense_id) = self.node_id_to_dense.get(&id) else {
            return false;
        };
        let name = name.into();
        let is_bypass_param = name.as_ref() == "bypass";
        let resolved_idx = self
            .nodes
            .get(dense_id)
            .and_then(Option::as_ref)
            .and_then(|node| {
                node.parameters()
                    .iter()
                    .position(|p| p.name.eq_ignore_ascii_case(name.as_ref()))
                    .map(|idx| idx as u32)
            });
        if let Some(Some(node)) = self.nodes.get_mut(dense_id) {
            node.set_parameter(&name, DataValue::Control(val));
            if let Some(param_idx) = resolved_idx {
                self.modulation_runtime
                    .update_tracked_base_param_value(dense_id, param_idx, val);
            }
            self.midi_learn_state
                .notify_software_param_changed(&id, &name, val);
            if is_bypass_param {
                let bypassed = val >= 0.5;
                node.set_bypass(bypassed);
                node.handle_message(crate::graph::GraphMessage::SetBypass(bypassed));
                let internal = Self::node_uses_internal_smoothed_bypass(node.as_ref());
                self.record_engine_node_bypass(dense_id, id, bypassed && !internal);
                self.recompute_active_nodes_preserving_master_fx_bypass();
            }
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests;
