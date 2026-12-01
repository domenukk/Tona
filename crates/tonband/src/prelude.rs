//! Ergonomic `no_std` + `alloc` prelude for embedding `tonband` in applications, games,
//! plugins, and firmware.
//!
//! Import `tonband::prelude::*` to bring [`EmbeddedModularGraph`], [`EmbeddedGraphError`],
//! typed module catalog descriptors, core [`GraphNode`] authoring traits and macros
//! ([`audio_node`], [`ParamEnum`]), [`AudioBufferPool`], MIDI events, and (when the
//! `realtime-cpal` feature is enabled) `RealtimeAudioDriver` into scope.
//!
//! # Examples
//!
//! ```
//! use tonband::prelude::*;
//!
//! let mut graph = EmbeddedModularGraph::new(48_000.0);
//! graph.chain(&[(1, "PolySynth"), (2, "ZdfFilter")])?;
//!
//! let cutoff = graph
//!     .param_index(2, "cutoff")
//!     .expect("ZdfFilter cutoff index");
//! assert!(graph.set_node_parameter_fast(2, cutoff, 1_800.0));
//! assert!(graph.note_on(1, 0, 60, 0.85, 0));
//!
//! let mut stereo_interleaved = [0.0_f32; 512];
//! assert_eq!(graph.render_interleaved_into(&mut stereo_interleaved), 256);
//! assert!(graph.peak_left() > 0.0);
//! # Ok::<(), EmbeddedGraphError>(())
//! ```

#[cfg(feature = "realtime-cpal")]
pub use crate::RealtimeAudioDriver;
pub use crate::{
    AudioBuffer, AudioBufferPool, AudioCommand, DataBatch, DataType, DataValue, EmbeddedGraphError,
    EmbeddedModularGraph, EmbeddedModuleDescriptor, EmbeddedModuleSummary, GraphNode, MidiEvent,
    NodeDefinition, NodeId, ParamEnum, PortDefinition, ProcessContext, TimedMidiEvent, audio_node,
    embedded_graph::{EmbeddedParameterDescriptor, EmbeddedPortDescriptor},
    graph::{ParameterDefinition, PortType},
    modules::ModuleRegistry,
};
