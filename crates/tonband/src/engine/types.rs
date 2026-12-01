#[cfg(feature = "std")]
use alloc::boxed::Box;
use alloc::{borrow::Cow, string::String, sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

#[cfg(feature = "std")]
use crossbeam_channel::Receiver;

pub use crate::graph::GraphTelemetry;
#[cfg(feature = "std")]
use crate::graph::{DataBatch, GraphNode};
use crate::{
    commands::AudioCommand,
    graph::{DataValue, DenseNodeId, NodeId},
};

/// Trait for receiving audio commands from a producer (e.g. a UI thread).
pub trait CommandReceiver {
    /// Attempt to receive a pending command without blocking.
    fn try_receive(&self) -> Option<AudioCommand>;
}

#[cfg(feature = "std")]
impl CommandReceiver for Receiver<AudioCommand> {
    fn try_receive(&self) -> Option<AudioCommand> {
        // NOLINT: this trait method returns Option; a `try_recv` error (empty or disconnected channel) is correctly mapped to `None`.
        self.try_recv().ok()
    }
}

/// A parameter change notification sent from the audio thread to the UI.
#[derive(Clone, Debug)]
pub struct MonitorMessage {
    /// The graph node that emitted the message.
    pub node_id: NodeId,
    /// Name of the parameter being reported.
    pub param_name: String,
    /// Current value of the parameter.
    pub value: f32,
}

/// Runtime diagnostics counters for DSP load and real-time sink queue health monitoring.
#[derive(Debug, Clone)]
pub struct AudioDiagnostics {
    /// Number of audio callbacks that exceeded the CPU budget.
    pub high_load_count: Arc<AtomicU32>,
    /// Duration of the most recent DSP cycle in microseconds.
    pub last_dsp_micros: Arc<AtomicU32>,
    /// Active hardware output sample rate in Hz (`48_000`, `44_100`, etc.).
    pub sample_rate_hz: Arc<AtomicU32>,
    /// Live unplayed output buffer + driver latency in audio frames for visual playhead sync.
    pub output_latency_frames: Arc<AtomicU32>,
    /// Total visualizer status frames dropped due to a full IPC status queue.
    pub dropped_visualizer_status_count: Arc<AtomicUsize>,
    /// Total live-preview video frames dropped across active `VideoOutNode` sinks.
    pub dropped_video_frames: Arc<AtomicUsize>,
}

impl Default for AudioDiagnostics {
    fn default() -> Self {
        Self {
            high_load_count: Arc::new(AtomicU32::new(0)),
            last_dsp_micros: Arc::new(AtomicU32::new(0)),
            sample_rate_hz: Arc::new(AtomicU32::new(crate::constants::DEFAULT_SAMPLE_RATE as u32)),
            output_latency_frames: Arc::new(AtomicU32::new(0)),
            dropped_visualizer_status_count: Arc::new(AtomicUsize::new(0)),
            dropped_video_frames: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl AudioDiagnostics {
    /// Publishes the latest [`GraphTelemetry`] counters with zero allocations.
    #[inline]
    pub fn record_graph_telemetry(&self, telemetry: GraphTelemetry) {
        self.dropped_visualizer_status_count
            .store(telemetry.dropped_visualizer_status_count, Ordering::Relaxed);
        let capped_video_drops = telemetry.dropped_video_frames.min(usize::MAX as u64) as usize;
        self.dropped_video_frames
            .store(capped_video_drops, Ordering::Relaxed);
    }
}

/// A reference to a buffer slot in the engine's processing graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BufferRef {
    /// Audio buffer at the given slot index.
    Audio(usize),
    /// Feedback-delay buffer at the given slot index.
    Feedback(usize),
    /// MIDI buffer at the given slot index.
    Midi(usize),
    /// Control-rate (scalar) buffer at the given slot index.
    Control(usize),
    /// No buffer is allocated.
    Empty,
}

/// A topology validation error detected during buffer assignment.
///
/// Uses structured variants instead of heap-allocated `String`s so that
/// errors can be recorded on the real-time audio thread without calling
/// `format!()`.  Consumers that need human-readable text can call
/// `.to_string()` on the UI thread via the [`core::fmt::Display`] impl.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationError {
    /// The source node has no output port at the given index.
    MissingOutputPort {
        /// The node whose output port was referenced.
        node: NodeId,
        /// The port index that does not exist.
        port: usize,
    },
    /// The target node has no input port at the given index.
    MissingInputPort {
        /// The node whose input port was referenced.
        node: NodeId,
        /// The port index that does not exist.
        port: usize,
    },
}

impl core::fmt::Display for ValidationError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::MissingOutputPort { node, port } => {
                write!(f, "Node {node:?} has no output port index {port}")
            }
            Self::MissingInputPort { node, port } => {
                write!(f, "Node {node:?} has no input port index {port}")
            }
        }
    }
}

/// Describes how a node's input/output ports are mapped to buffer slots.
#[derive(Debug, Clone)]
pub struct NodeAllocation {
    /// Buffer references for each input port.
    pub inputs: Vec<BufferRef>,
    /// Buffer references for each output port.
    pub outputs: Vec<BufferRef>,
    /// Dense ID of the first FX-rack track, if applicable.
    pub first_fx_track_id: Option<usize>,
    /// Dense ID of the output track, if applicable.
    pub output_track_id: Option<usize>,
}

/// Per-voice state used by the polyphonic voice allocator.
#[derive(Debug, Clone)]
pub struct TrackVoiceContext {
    /// Whether this voice is currently producing audio.
    pub is_active: bool,
    /// Whether a note-off has been received and the voice is in release.
    pub is_released: bool,
    /// MIDI note number that triggered this voice.
    pub note_id: u8,
    /// Dense node IDs of all graph nodes belonging to this voice.
    pub node_ids: Vec<DenseNodeId>,
    /// Total number of samples this voice has been active.
    pub active_samples: u64,
    /// Most recent RMS level of this voice's output.
    pub last_rms: f32,
}

/// Read-only context passed to each node during the render loop,
/// providing access to shared engine state (automation, modulation,
/// buffer slots, and bypass fading).
pub struct NodeLookupContext<'a> {
    /// Scratch space for automation curves.
    pub automation_buffers_scratch: &'a [Option<crate::graph::AutomationBuffer>],
    /// Per-node automation mappings: (`param_index`, `buffer_slot`).
    pub node_parameter_automations: &'a [Option<Vec<(u32, usize)>>],
    /// Per-node modulation source mappings.
    pub node_modulations: &'a [Option<Vec<crate::graph::CompiledNodeModulation>>],
    /// Mapping from logical `NodeId` to dense index.
    pub node_id_to_dense: &'a hashbrown::HashMap<NodeId, DenseNodeId>,
    /// Buffer-slot allocations for every node.
    pub node_allocations: &'a [Option<NodeAllocation>],
    /// Current buffer contents (audio, MIDI, control, etc.).
    pub buffers: &'a [Option<DataValue>],
    /// Flags indicating which parameters are being externally overridden.
    pub parameter_overrides: &'a [[bool; crate::graph::context::MAX_NODE_PARAMS]],
    /// Optional status queue for reporting diagnostics.
    pub status_queue: Option<&'a crate::queues::StatusQueue>,
    /// Per-node bypass fade coefficients.
    pub node_bypass_fades: &'a [f32],
}

impl core::fmt::Debug for NodeLookupContext<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "NodeLookupContext {{ .. }}")
    }
}

/// Bundles a graph node with its pre-resolved inputs for single-threaded processing.
#[cfg(feature = "std")]
pub struct NodeProcessingInputs<'a> {
    /// The boxed graph node to process.
    pub node: Box<dyn GraphNode>,
    /// Pre-built input batch for this node.
    pub inputs: DataBatch,
    /// Per-input delay lines for latency compensation.
    pub delays: Option<hashbrown::HashMap<usize, Option<crate::dsp::DelayLine>>>,
    /// Target delay frame counts for each compensated input.
    pub delay_frames: Option<&'a hashbrown::HashMap<usize, u32>>,
    /// Automation curve ports to inject before processing.
    pub automation_ports: Option<&'a Vec<(usize, Option<u32>, usize)>>,
}

#[cfg(feature = "std")]
impl core::fmt::Debug for NodeProcessingInputs<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "NodeProcessingInputs {{ .. }}")
    }
}

/// A real-time audio tracking tap that streams samples to an external consumer.
#[derive(Debug)]
pub struct InternalTrackingTap {
    /// Name of the port being tapped.
    pub port_name: Cow<'static, str>,
    /// Ring-buffer producer for streaming samples.
    pub producer: crate::graph::SendProducer<f32>,
    /// Optional resampler for rate-converting to the consumer's sample rate.
    pub resampler: Option<crate::resample::StreamingLinearResampler>,
    /// Scratch buffer used during resampling.
    pub resample_scratch: Vec<f32>,
}

// SAFETY: InternalTrackingTap contains a `SendProducer<f32>` only written via `&mut self` during the audio render pass; no concurrent access.
unsafe impl Sync for InternalTrackingTap {}

/// Maximum number of inline tail stages fused into a single [`ParallelTask`] chain.
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub const MAX_PARALLEL_CHAIN_TAIL: usize = 7;

/// One sequential tail stage inside a fused parallel [`crate::graph::RenderExecutionUnit::Chain`].
#[derive(Debug, Default)]
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub struct ChainTailStage {
    /// Dense index of this tail node in `AudioThreadState::nodes`.
    pub(crate) dense_id: DenseNodeId,
    /// Logical UUID of this tail node.
    pub(crate) real_node_id: NodeId,
    /// Temporarily extracted graph node for worker-thread execution.
    pub(crate) node: Option<Box<dyn GraphNode>>,
    /// Expected input port count from `NodeAllocation::inputs`.
    pub(crate) input_port_count: u16,
    /// Consecutive silent samples counter for auto-suspend.
    pub(crate) silent_samples: usize,
    /// Current bypass fade coefficient.
    pub(crate) bypass_fade: f32,
    /// Output buffer refs for bypass/silent output synthesis.
    pub(crate) output_refs: smallvec::SmallVec<[BufferRef; 4]>,
}

/// A self-contained work unit for the parallel audio processing thread pool.
///
/// Each task carries a single graph node (plus optional fused linear chain tail
/// stages), its inputs/outputs, and all metadata needed to process it
/// independently on a worker thread.
#[derive(Debug)]
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub struct ParallelTask {
    /// Dense index of the head node in the engine's node array.
    pub(crate) node_id: DenseNodeId,
    /// Dense index of the final node writing outgoing outputs (`== node_id` when `chain_tail_len == 0`).
    pub(crate) final_dense_id: DenseNodeId,
    /// Logical UUID of the head node (for logging and diagnostics).
    pub(crate) real_node_id: NodeId,
    /// The head graph node to process (temporarily moved out of the engine).
    pub(crate) node: Option<Box<dyn GraphNode>>,
    /// Pre-built input data batch.
    pub(crate) inputs: DataBatch,
    /// Per-input delay lines for plugin-delay compensation.
    pub(crate) delays: Option<hashbrown::HashMap<usize, Option<crate::dsp::DelayLine>>>,
    /// Target delay frame counts for each compensated input.
    pub(crate) delay_frames: Option<hashbrown::HashMap<usize, u32>>,
    /// Automation curves to inject into the node's input batch.
    pub(crate) automation_to_inject: Vec<(usize, crate::graph::AutomationBuffer)>,
    /// Per-parameter automation curves resolved from the arranger.
    pub(crate) parameter_automation: Vec<(u32, crate::graph::AutomationBuffer)>,
    /// Consecutive silent output samples (for auto-suspend heuristic).
    pub(crate) silent_samples: usize,
    /// Current bypass fade coefficient (0.0 = fully bypassed, 1.0 = active).
    pub(crate) bypass_fade: f32,
    /// Output data batch written by the worker thread.
    pub(crate) outputs: Option<DataBatch>,
    /// Buffer slot references for writing outputs back to the engine.
    pub(crate) output_refs: smallvec::SmallVec<[BufferRef; 8]>,
    /// Number of active fused linear chain stages in `chain_tail`.
    pub(crate) chain_tail_len: u8,
    /// Inline fused linear chain tail stages executed sequentially on the same worker thread.
    pub(crate) chain_tail: [ChainTailStage; MAX_PARALLEL_CHAIN_TAIL],
}

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
impl ParallelTask {
    /// Creates an empty pre-allocated `ParallelTask` slot with the given `inputs` batch.
    #[must_use]
    pub fn new_empty(inputs: DataBatch) -> Self {
        Self {
            node_id: 0,
            final_dense_id: 0,
            real_node_id: NodeId::default(),
            node: None,
            inputs,
            delays: None,
            delay_frames: Some(hashbrown::HashMap::with_capacity(16)),
            automation_to_inject: Vec::with_capacity(64),
            parameter_automation: Vec::with_capacity(64),
            silent_samples: 0,
            bypass_fade: 0.0,
            outputs: None,
            output_refs: smallvec::SmallVec::new(),
            chain_tail_len: 0,
            chain_tail: core::array::from_fn(|_| ChainTailStage::default()),
        }
    }
}
