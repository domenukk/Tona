use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    buffer_pool::AudioBufferPool,
    graph::{
        DataBatch, DataValue, DenseNodeId, GraphMessage, ParameterDefinition, PortDefinition,
        ProcessContext,
    },
};

/// Unique identifier for a node in the graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[cfg_attr(
    feature = "bevy",
    derive(bevy_reflect::Reflect, bevy_ecs::component::Component)
)]
#[derive(Default)]
pub struct NodeId(#[cfg_attr(feature = "bevy", reflect(ignore))] pub Uuid);

#[cfg(not(feature = "std"))]
use core::sync::atomic::{AtomicU32, Ordering};

#[cfg(not(feature = "std"))]
static NODE_ID_COUNTER: AtomicU32 = AtomicU32::new(1);

impl NodeId {
    /// Creates a new random `NodeId`.
    #[must_use]
    pub fn new() -> Self {
        #[cfg(feature = "std")]
        {
            Self(Uuid::new_v4())
        }
        #[cfg(not(feature = "std"))]
        {
            let val = NODE_ID_COUNTER.fetch_add(1, Ordering::Relaxed);
            Self(Uuid::from_u64_pair(0, u64::from(val)))
        }
    }
}

/// Generates a new unique `NodeId`.
#[must_use]
pub fn generate_node_id() -> NodeId {
    NodeId::new()
}

/// An execution unit represents either a single node or a chain of nodes to be executed together.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ExecutionUnit {
    /// A single node in the graph.
    Node(NodeId),
    /// A chain of nodes that must be executed sequentially (Optimization).
    Chain(Vec<NodeId>),
}

/// Execution unit optimized for the render thread, using dense IDs.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RenderExecutionUnit {
    /// A single node in the graph.
    Node(DenseNodeId),
    /// A chain of nodes that must be executed sequentially (Optimization).
    Chain(Vec<DenseNodeId>),
}

/// Definition of a node's interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
#[derive(Default)]
pub struct NodeDefinition {
    /// Display name of the node.
    pub name: String,
    /// Input ports.
    pub inputs: Vec<PortDefinition>,
    /// Output ports.
    pub outputs: Vec<PortDefinition>,
}

impl NodeDefinition {
    /// Returns the index of an output port by name.
    #[must_use]
    pub fn pin_index(&self, name: &str) -> Option<usize> {
        self.outputs.iter().position(|p| p.name == name)
    }

    /// Releases editor-only port documentation and group label strings not consulted by
    /// `AudioThreadState` at runtime, shrinking retained `NodeDefinition` heap footprint.
    pub fn compact_for_runtime(&mut self) {
        for port in self.inputs.iter_mut().chain(self.outputs.iter_mut()) {
            port.documentation = String::new();
            port.group = None;
            port.name.shrink_to_fit();
            port.data_types.shrink_to_fit();
        }
        self.name.shrink_to_fit();
        self.inputs.shrink_to_fit();
        self.outputs.shrink_to_fit();
    }
}

/// What a module constructor's leading positional argument means (`Tona` SPEC §8.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LeadingArgument {
    /// Every positional argument binds one of the module's declared parameters.
    #[default]
    None,
    /// The first argument picks the module's variant (`Drum(#kick)`).
    Variant,
    /// The first argument names what the module plays, renders or hosts
    /// (`Sample("snare.wav")`, `VideoOut(scene)`, `Clap("Diva.clap")`).
    Source,
    /// Every positional argument is a member track (`Layer(a, b)`).
    Members,
}

/// Trait alias for threading bounds (Send + Sync).
pub trait GraphNodeBounds: Send + Sync {}
impl<T: ?Sized + Send + Sync> GraphNodeBounds for T {}

#[macro_export]
macro_rules! impl_graph_node_as_any {
    ($($t:tt)*) => {
        fn as_any(&self) -> &dyn core::any::Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn core::any::Any {
            self
        }
    };
}

/// Trait that all audio nodes must implement.
pub trait GraphNode: GraphNodeBounds + core::fmt::Debug + 'static {
    /// Strict typing support.
    fn as_any(&self) -> &dyn core::any::Any;
    fn as_any_mut(&mut self) -> &mut dyn core::any::Any;

    /// Returns the definition of the node's ports.
    fn definition(&self) -> NodeDefinition;

    /// Returns whether this node is eligible for JIT JIT-clustering optimization.
    /// Dynamic multi-port nodes (like Mixers) should return `false`.
    fn can_cluster(&self) -> bool {
        true
    }

    /// What the constructor's leading positional argument means; [`LeadingArgument::None`]
    /// unless the node declares `#[node(leading = "...")]`.
    fn leading_argument(&self) -> LeadingArgument {
        LeadingArgument::None
    }

    /// Processes a buffer of audio.
    fn process_buffer(
        &mut self,
        inputs: DataBatch,
        frames: usize,
        pool: &mut AudioBufferPool,
        ctx: &ProcessContext<'_>,
    ) -> DataBatch;

    // ── Lifecycle ──────────────────────────────────────────────────────

    /// Called when the node is added to an active graph or the audio
    /// engine restarts. Allocate working buffers and configure DSP
    /// for the given sample rate and maximum block size.
    ///
    /// # Contract
    /// - **May** allocate (this is NOT the hot path).
    /// - Called before the first `process_buffer`.
    fn activate(&mut self, _sample_rate: f64, _max_frames: usize) {}

    /// Called when the node is removed from the active graph or the
    /// audio engine is shutting down. Release working buffers.
    fn deactivate(&mut self) {}

    /// Resets all internal DSP state (delay lines, filter history, etc.).
    ///
    /// Called by the engine when:
    /// - The transport loops back to the start
    /// - The user seeks to a new position
    /// - A new song is loaded
    ///
    /// # Contract
    /// - Must NOT allocate or block.
    /// - Must preserve parameter values (only clear transient DSP state).
    fn reset(&mut self) {}

    /// Returns the number of samples this node continues producing output
    /// after its input goes silent (e.g. reverb/delay tail).
    ///
    /// Return `0` for nodes with no tail (default).
    /// Return `u32::MAX` for infinite tails (e.g. feedback loops).
    fn tail_samples(&self) -> u32 {
        0
    }

    /// Process parameter changes when audio is stopped (CLAP flush mode).
    ///
    /// Called instead of `process_buffer` when the transport is paused but
    /// parameter automation still needs to be applied (e.g. for UI feedback).
    fn flush(&mut self) {}

    // ── Parameters ─────────────────────────────────────────────────────

    /// Sets a parameter value (control signal or UI update).
    fn set_parameter(&mut self, _name: &str, _value: DataValue) {}

    /// Gets a parameter value (for UI sync).
    fn get_parameter(&self, _name: &str) -> Option<DataValue> {
        None
    }

    /// Sets a parameter value by index (zero-cost optimization).
    fn set_parameter_fast(&mut self, _idx: u32, _value: f32) {}

    /// Gets a parameter value by index (zero-cost optimization).
    fn get_parameter_fast(&self, _idx: u32) -> Option<f32> {
        None
    }

    /// Sets a string parameter value (e.g. file paths).
    fn set_string_parameter(&mut self, _name: &str, _value: &str) {}

    /// Gets a string parameter value.
    fn get_string_parameter(&self, _name: &str) -> Option<String> {
        None
    }

    // ── Messages & Status ──────────────────────────────────────────────

    /// Handles a single MIDI event without allocation.
    ///
    /// Called from the audio hot path for sample-accurate event dispatch.
    /// The default implementation wraps the event in a `Vec` and forwards to
    /// `handle_message`, but nodes **should** override this to avoid the
    /// allocation.
    fn handle_midi_event(&mut self, event: crate::events::TimedMidiEvent) {
        self.handle_message(GraphMessage::SingleMidiEvent(event));
    }

    /// Handles a message sent to the node.
    fn handle_message(&mut self, _message: GraphMessage) {}

    /// Returns dynamic display info for the UI.
    fn get_display_info(&self) -> Option<String> {
        None
    }

    /// Returns the latency of the node in samples.
    fn latency_samples(&self) -> u32 {
        0
    }

    /// Returns any status updates to be sent back to the UI.
    fn poll_status(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }

    /// Returns true if this node is computationally expensive.
    fn is_heavy(&self) -> bool {
        false
    }

    /// Returns the list of parameter definitions for UI generation.
    fn parameters(&self) -> Vec<ParameterDefinition> {
        Vec::new()
    }

    /// Returns any internal MIDI events destined for output (`StatusUpdate`).
    fn get_midi_output(&mut self) -> Option<alloc::vec::Vec<crate::events::TimedMidiEvent>> {
        None
    }

    /// Returns true if the node is currently bypassed.
    fn is_bypassed(&self) -> bool {
        false
    }

    /// Returns true if this node generates output even without input (e.g. oscillator, arranger).
    fn is_generator(&self) -> bool {
        false
    }

    /// Sets the bypass state of the node.
    fn set_bypass(&mut self, _bypass: bool) {}

    /// Declares what subsystem role this node serves for dead-subgraph pruning and inline bypass.
    fn subsystem_role(&self) -> NodeSubsystemRole {
        NodeSubsystemRole::PureProcessor
    }

    /// Returns the current active voice count for this node.
    fn active_voices(&self) -> u32 {
        0
    }

    /// Returns true if this node can be automatically bypassed during DSP overload.
    fn can_auto_bypass(&self) -> bool {
        false
    }

    /// Ticks background tasks for this node (used in `no_std`).
    fn tick(&mut self) -> bool {
        false
    }
}

/// Declares what subsystem a node serves so the scheduler can prune dead subgraphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[cfg_attr(feature = "bevy", derive(bevy_reflect::Reflect))]
pub enum NodeSubsystemRole {
    /// Pure generator or processor; only active if at least one downstream active sink depends on it.
    #[default]
    PureProcessor,
    /// Contributes to hardware or file audio output (`MasterBusNode`, track outputs, hardware routes).
    AudioSink,
    /// Extracts visual features or renders video frames (`VideoOutNode`).
    VideoSink,
    /// Emits external control/hardware signals (`OscOutNode`, `DmxOutNode`, `MidiOutputNode`, `CvOutNode`, `ShmSinkNode`, `NetworkDspNode`).
    ExternalSignalSink,
    /// Emits UI telemetry only (`VisualizerNode`, `LufsMeterNode`, `SpectrumAnalyzerNode`, `TruePeakMeterNode`, `CorrelationMeterNode`).
    UiTelemetrySink,
}

impl NodeSubsystemRole {
    /// Returns true if this node's subsystem role is enabled in `mask`.
    /// `PureProcessor` nodes are always enabled when reached by an active root sink.
    #[inline]
    #[must_use]
    pub const fn is_enabled_in(self, mask: crate::graph::context::RenderSubsystemMask) -> bool {
        use crate::graph::context::RenderSubsystemMask;
        match self {
            Self::PureProcessor => true,
            Self::AudioSink => mask.contains(RenderSubsystemMask::AUDIO_OUT),
            Self::VideoSink => mask.contains(RenderSubsystemMask::VIDEO_OUT),
            Self::ExternalSignalSink => mask.contains(RenderSubsystemMask::EXTERNAL_SIGNAL_OUT),
            Self::UiTelemetrySink => mask.contains(RenderSubsystemMask::UI_TELEMETRY),
        }
    }
}

/// Fallback trait used by `#[audio_node]` macro for delegation.
/// Nodes implementing `handle_message_impl` etc. get auto-delegation.
pub trait NodeImplFallback {
    fn handle_message_impl(&mut self, _msg: crate::graph::GraphMessage) {}
    fn handle_midi_event_impl(&mut self, event: crate::events::TimedMidiEvent) {
        self.handle_message_impl(crate::graph::GraphMessage::SingleMidiEvent(event));
    }
    fn active_voices_impl(&self) -> u32 {
        0
    }
    fn poll_status_impl(&mut self) -> Option<crate::status::StatusUpdate> {
        None
    }
    fn get_midi_output_impl(&mut self) -> Option<alloc::vec::Vec<crate::events::TimedMidiEvent>> {
        None
    }
    fn latency_samples_impl(&self) -> u32 {
        0
    }
    fn is_heavy_impl(&self) -> bool {
        false
    }
    fn reset_impl(&mut self) {}
    fn tail_samples_impl(&self) -> u32 {
        0
    }
    fn activate_impl(&mut self, _sample_rate: f64, _max_frames: usize) {}
    fn deactivate_impl(&mut self) {}
    fn flush_impl(&mut self) {}
    fn get_parameter_impl(&self, _name: &str) -> Option<crate::graph::DataValue> {
        None
    }
    fn set_parameter_impl(&mut self, _name: &str, _value: crate::graph::DataValue) {}
    fn set_string_parameter_impl(&mut self, _name: &str, _value: &str) {}
    fn get_string_parameter_impl(&self, _name: &str) -> Option<String> {
        None
    }
    fn extra_parameters_impl(&self) -> Vec<ParameterDefinition> {
        Vec::new()
    }
    fn is_bypassed_impl(&self) -> bool {
        false
    }
    fn set_bypass_impl(&mut self, _bypass: bool) {}
    fn subsystem_role_impl(&self) -> NodeSubsystemRole {
        NodeSubsystemRole::PureProcessor
    }
}
impl<T> NodeImplFallback for T {}
