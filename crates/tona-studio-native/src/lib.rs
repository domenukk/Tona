//! `tona_studio_native`: Native background worker thread and push port for Tona Studio.
//!
//! Hosts `StudioCore` on a dedicated background thread fed by a bounded lock-free
//! channel, pushing state deltas, diagnostics, rejects, and 60 Hz real-time telemetry
//! asynchronously to a registered C-ABI callback / Dart `NativeCallable.listener`
//! without blocking the UI thread or polling.

pub mod diagnostics;
pub mod export;
pub mod ffi;
pub mod midi;
pub mod persistence;
pub mod worker;

pub use ffi::{
    NativeStudioInstance, tona_studio_native_create, tona_studio_native_destroy,
    tona_studio_native_free_buffer, tona_studio_native_free_string,
    tona_studio_native_in_flight_buffers, tona_studio_native_post_command,
    tona_studio_native_post_command_bytes, tona_studio_native_register_callback,
    tona_studio_native_total_allocated_buffers, tona_studio_native_total_freed_buffers,
};
pub use persistence::{
    WorkerPersistence, collect_export_diagnostics, collect_workspace_diagnostics,
};
pub use worker::{
    CALIBRATION_TEST_TONE_AMPLITUDE, CALIBRATION_TEST_TONE_HZ, CalibrationTestToneControl,
    CalibrationTestToneGenerator, DEFAULT_CHANNEL_CAPACITY, EventCallback, StudioWorkerHandle,
    apply_native_quantized_launch, discover_vst3_plugins_in_search_path,
};
