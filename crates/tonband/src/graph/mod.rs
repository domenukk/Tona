//! Audio processing graph infrastructure.
//!
//! Provides the node graph abstraction: audio buffers, processing
//! context, inter-node data values, graph messages, and the core
//! `GraphNode` trait that all audio modules implement.

/// Audio buffer types and operations.
pub mod buffers;
/// Processing context passed to graph nodes during rendering.
pub mod context;
/// Dynamic data values for inter-node communication.
pub mod data_value;
/// Messages exchanged between the host and graph nodes.
pub mod message;
/// Graph node traits, definitions, and execution units.
pub mod node;
/// Lightweight parameter binding helpers.
pub mod param;
/// Full parameter definition, smoothing, and modulation.
pub mod parameter;
/// Serializable audio graph patch (preset) representation.
pub mod patch;
/// Port identifiers, types, and definitions.
pub mod port;
/// Lock-free SPSC synchronization primitives.
pub mod sync;
/// Transport state (playback position, BPM, time signature).
pub mod transport;
/// Real-time visualizer / waveform output.
pub mod visualizer;
/// Audio/data wiring between graph node ports.
pub mod wire;

pub use buffers::{AudioBuffer, AudioBufferExt, AutomationBuffer};
pub use context::{DebugStorage, ProcessContext, RenderSubsystemMask};
pub use data_value::{DataBatch, DataType, DataValue};
pub use message::{CustomGraphMessage, GraphMessage, LoopMode, RecordMode};
pub use node::{
    ExecutionUnit, GraphNode, GraphNodeBounds, LeadingArgument, NodeDefinition, NodeId,
    NodeSubsystemRole, RenderExecutionUnit, generate_node_id,
};
pub use param::{BoolParam, EnumParam, Param};
pub use parameter::{
    CompiledNodeModulation, GraphParameterSmoother, ModulationSource, NoteExpression, ParamEnum,
    ParamFlags, ParamFormat, ParamUnit, ParameterDefinition, PolarityMode, ScalingCurve,
};
pub use patch::Patch;
pub use port::{DenseNodeId, PortDefinition, PortId, PortType};
pub use sync::{SendConsumer, SendProducer};
pub use transport::{TempoMap, TempoPoint, Transport};
pub use visualizer::{GraphTelemetry, VisualizerOutput};
pub use wire::Wire;

pub use crate::buffer_pool::AudioBufferPool;
