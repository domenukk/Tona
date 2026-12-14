#![doc = include_str!("../README.md")]
#![cfg_attr(feature = "document-features", doc = document_features::document_features!())]
#![cfg_attr(not(feature = "std"), no_std)]
// Lints are managed in workspace Cargo.toml
pub extern crate self as audio_engine;
pub extern crate self as tonband;
pub use serde;
#[cfg(feature = "serde-typetag")]
pub use typetag;

// WE MUST NOT ADD MORE ALLOW VALUES HERE!

#[cfg(any(feature = "std", test))]
extern crate std;

#[doc(hidden)]
#[macro_use]
pub extern crate alloc;

/// Ahead-of-time compiled DSP exports.
#[cfg(feature = "aot-exports")]
pub mod aot;
/// Lock-free audio buffer pool for real-time allocation.
pub mod buffer_pool;
/// Cursor-based undo/redo command history.
pub mod command_history;
/// Host-to-engine command protocol.
pub mod commands;
/// Engine-wide numeric constants and tuning knobs.
pub mod constants;
pub mod cycle_trace;
/// Serializable data model for sequencer, comping, and patches.
pub mod data_model;
pub mod deferred_drop;
/// Digital signal processing primitives.
pub mod dsp;
/// Shared `no_std` + `alloc` modular DSP graph embedding SDK.
pub mod embedded_graph;
/// Audio thread state machine and render loop.
pub mod engine;
/// MIDI, clock, and unified event types.
pub mod events;
/// Fast math approximations suitable for real-time DSP.
pub mod fast_math;
/// Wait-free zero-allocation AAA game-audio primitives (adaptive stems, HDR windowing, spatial-3D).
pub mod game_audio;
/// Audio graph: nodes, wires, ports, and parameters.
pub mod graph;
pub mod hw;
/// Audio I/O (file read/write, device enumeration).
#[cfg(feature = "std")]
pub mod io;
/// Lock-free external signal event types for `no_std` builds.
#[cfg(not(feature = "std"))]
pub mod io {
    pub mod external_worker;
    pub use external_worker::*;
}
/// JIT compilation for user-defined DSP expressions.
#[cfg(feature = "jit")]
pub mod jit;
/// Lightweight logging macros (QEMU-safe, `no_std` compatible).
#[macro_use]
pub mod logging;
/// Background audio analysis (spectral, BPM, key detection).
#[cfg(feature = "std")]
pub mod background_analyzer;
/// Background offline render pipeline.
#[cfg(feature = "std")]
pub mod background_renderer;
/// Generic background worker thread for async tasks.
#[cfg(feature = "std")]
pub mod background_worker;
/// C FFI bindings for embedding the engine in non-Rust hosts.
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub mod c_api;
/// Sample-accurate transport clock and metronome click generator.
pub use modules::metronome;
/// MIDI Learn system for mapping hardware CC controls to parameters.
pub mod midi_learn;
/// Mock implementations for testing without real audio hardware.
pub mod mock;
/// Audio processing modules (synths, effects, utilities).
pub mod modules;
/// Offline (non-real-time) audio rendering.
pub mod offline_renderer;
/// Patch serialization and deserialization.
pub mod persistence;
/// Pitch detection (autocorrelation, YIN).
pub mod pitch_detection;
/// Off-real-time immutable topology compilation, verification, and background plan builder.
pub mod plan_builder;
/// Ergonomic `no_std` + `alloc` re-exports for embedding and custom `GraphNode` authoring.
pub mod prelude;
/// Command and status queues for host ↔ engine communication.
pub mod queues;
/// Native real-time audio output driver using CPAL (`M1.1`).
#[cfg(feature = "realtime-cpal")]
pub mod realtime;
/// Sample-rate conversion and resampling.
pub mod resample;
/// Signal routing and bus topology.
pub mod routing;
/// Real-time safety assertions and guards.
#[cfg(any(feature = "std", test))]
pub mod safety;
/// Deterministic offline scheduling.
pub mod scheduler;
/// Embedded scripting (Rhai) for hardware controller surfaces.
#[cfg(feature = "scripting-rhai")]
pub mod scripting;
/// SFZ sampler format parser.
pub mod sfz;
/// SFZ file loader with audio decoding.
#[cfg(all(feature = "symphonia-web", feature = "super-nodes", feature = "std"))]
pub mod sfz_loader;
/// Shared-memory IPC for multi-process audio.
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
pub mod shm;
/// Disk-streaming and buffer spooling.
pub mod spooling;
/// Single-producer single-consumer ring buffer.
pub mod spsc;
/// Performance statistics collection.
pub mod stats;
/// Engine status updates sent to the host.
pub mod status;
/// AI stem separation logic.
pub mod stem_separation;
/// Real-time audio telemetry analyzer.
pub mod telemetry;
/// Music theory, scale calculations, chord resolution, and voicing algorithms.
pub mod theory;
/// Track-level state and management.
pub mod track;
/// Wait-free single-producer, single-consumer triple buffer (`no_std` + `alloc`).
pub mod triple_buffer;
/// Micro-tonal tuning systems.
pub mod tuning;
/// WASM SIMD DSP kernels.
#[cfg(feature = "simd")]
pub mod wasm_dsp;

/// Opt-in WebAssembly JavaScript API bindings (`feature = "wasm"`).
#[cfg(all(target_arch = "wasm32", feature = "wasm"))]
pub mod wasm_api;

/// Network peer tempo and beat-phase synchronization.
pub mod link_sync;
/// Universal modulation matrix, LFOs, and multi-segment curve modulators.
pub mod modulation;
/// Remote VST audio sub-mix streaming and stem freezing.
pub mod remote_vst;
/// Distributed clock synchronization and Link engine.
pub mod sync;

/// Systematic DSP module, filter, dynamics, warp, and polyphonic instrument evaluation harness.
pub mod eval_harness;

#[cfg(test)]
mod groovebox_dsp_tests;
/// Shared test utilities (sine buffers, context builders, etc.).
#[cfg(test)]
pub mod test_utils;

// Re-export common types and custom-node procedural macros (`#[audio_node]`, `#[derive(ParamEnum)]`)
pub use audio_engine_macros::{ParamEnum, audio_node};
pub use buffer_pool::AudioBufferPool;
pub use command_history::CommandHistory;
pub use commands::AudioCommand;
pub use embedded_graph::{
    EmbeddedGraphError, EmbeddedModularGraph, EmbeddedModuleDescriptor, EmbeddedModuleSummary,
};
pub use engine::{
    AudioThreadState, RtPromotionOutcome, WindowsTimerResolutionGuard,
    enable_windows_high_resolution_timer,
};
pub use events::{MidiEvent, TimedMidiEvent};
pub use graph::{
    AudioBuffer, DataBatch, DataType, DataValue, DenseNodeId, GraphNode, GraphTelemetry,
    NodeDefinition, NodeId, NodeSubsystemRole, ParamEnum, PortDefinition, ProcessContext,
    RenderExecutionUnit, RenderSubsystemMask, Wire,
};
pub use metronome::{
    METRONOME_BEAT_FREQ_HZ, METRONOME_BEAT_RELATIVE_GAIN, METRONOME_DOWNBEAT_FREQ_HZ,
    METRONOME_DOWNBEAT_PITCH_DROP_HZ, MetronomeClickEvent, MetronomeClickGenerator,
    SampleTransportClock, TransportClockSnapshot, VALID_COUNT_IN_BARS, db_to_linear_gain,
};
pub use mock::{AudioGraph, AudioSource};
pub use modules::{
    cv_out::ControlVoltageOutNode,
    dmx_out::DmxOutNode,
    midi_output::MidiOutputNode,
    osc_out::OscOutNode,
    shm_sink::ShmSinkNode,
    video_out::{
        MAX_VISUAL_STEMS, StemVisualFeatures, VISUAL_SCOPE_SAMPLES, VISUAL_SHADER_PARAMS,
        VISUAL_SPECTRUM_BINS, VideoOutNode, VisualFrameUniforms,
    },
};
#[cfg(feature = "std")]
pub use plan_builder::{BackgroundPlanBuilder, CompiledPlanReceiver, PlanBuilderError};
pub use plan_builder::{
    BufferSlotPlan, CompiledTopologyPlan, DEFAULT_DELAY_GC_QUEUE_CAPACITY,
    DEFAULT_PLAN_GC_QUEUE_CAPACITY, MIN_PDC_DELAY_CAPACITY, PdcDelayAssignment,
    PlanVerificationError, TopologyBuildInput, TopologyNodeSpec, compile_topology_plan,
    pdc_delay_capacity,
};
pub use queues::{CommandQueue, StatusQueue};
#[cfg(feature = "realtime-cpal")]
pub use realtime::{
    AudioDeviceInfo, RealtimeAudioCommand, RealtimeAudioConfig, RealtimeAudioDriver,
};
pub use status::{StatusDeliveryPriority, StatusUpdate};
pub use telemetry::{
    AsTrackAudio, AudioTelemetryAnalyzer, DEFAULT_ENGINE_TELEMETRY_TRACKS,
    MAX_MODULATION_TELEMETRY_ENTRIES, MeterTelemetrySnapshot, ModulationTelemetrySnapshot,
    POST_STOP_METER_DECAY_SECONDS, RealtimeTelemetry, RealtimeTelemetryFrame,
    STATUS_TELEMETRY_THROTTLE_HZ, TELEMETRY_FFT_SIZE, TELEMETRY_LUFS_FLOOR, TELEMETRY_MAX_FREQ_HZ,
    TELEMETRY_MIN_FREQ_HZ, TELEMETRY_SILENCE_FLOOR_DB, TELEMETRY_SPECTRUM_BINS, TrackAudioSlice,
    TrackMeterReading, TransportSnapshot, compute_buffer_budget_ns, compute_cpu_load_percent,
    fast_linear_to_dbfs, frequency_to_spectrum_bin, linear_to_dbfs, spectrum_bin_center_freq_hz,
    spectrum_bin_frequency_bounds_hz,
};
pub use triple_buffer::{TripleBufferConsumer, TripleBufferProducer, triple_buffer};

pub extern crate fast_rands;
pub extern crate hashbrown;
pub extern crate spin;
#[cfg(feature = "simd")]
pub extern crate wide;

/// Returns the current instant for CPU timing measurement.
///
/// Works on both native (`std::time::Instant`) and WASM (`performance.now()`).
#[cfg(feature = "std")]
#[inline]
#[must_use]
pub fn instant_now() -> instant::Instant {
    instant::Instant::now()
}

/// Returns the elapsed time in microseconds since the given instant.
#[cfg(feature = "std")]
#[inline]
#[must_use]
pub fn instant_elapsed_us(start: instant::Instant) -> u64 {
    start.elapsed().as_micros() as u64
}
