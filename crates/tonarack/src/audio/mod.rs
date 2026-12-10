//! Audio subsystem for TonaRack.
//!
//! Manages the audio backend, graph construction, real-time
//! rendering, and audio I/O for the application.

/// Audio backend interface and thread management.
pub mod backend;

/// Default audio graph implementation.
pub mod default_graph;
/// Same-origin embedded plugin iframe bridge (`?embed=1&plugin=<id>`).
#[cfg(feature = "std")]
pub mod embed_bridge;
/// Audio feedback mechanisms (monitoring).
pub mod feedback;
/// Core audio graph data structures (Node, Wire, Graph).
pub mod graph;
/// In-process audio plugin hosting wrapper node.
#[cfg(feature = "std")]
pub mod host;

#[cfg(feature = "std")]
pub mod freeze;
/// MIDI Input/Output handling.
pub mod midi_io;
/// MIDI CC mapping table.
pub mod midi_mapping;
/// High-level music control (Transport).
pub mod music;
/// Networked collaboration.
pub mod net;
/// Factory for creating audio nodes.
pub mod node_factory;
/// Persistence for audio graph state.
#[cfg(feature = "std")]
pub mod persistence;
/// Shared polyphonic fallback synthesizer for VST3 and CLAP plugin wrappers.
#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "std"
))]
pub mod plugin_synth;
/// Universal Control Surface Scripting.
#[cfg(all(
    not(any(target_arch = "wasm32", target_os = "android")),
    feature = "python"
))]
pub mod scripting;

/// Mock transport for testing and layout verification.
pub mod transport_layout;

/// Audio file decoding (MP3, WAV, etc.).
#[cfg(feature = "std")]
pub mod decoder;
#[cfg(feature = "std")]
pub mod recording_service;

pub use audio_engine::{buffer_pool, dsp, offline_renderer, resample, scheduler};
