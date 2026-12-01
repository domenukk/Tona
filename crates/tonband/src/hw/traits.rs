//! Unified `no_std`-compatible hardware audio driver trait and callback metadata.

use alloc::sync::Arc;
use core::{fmt, sync::atomic::AtomicBool};

use super::{latency::HwLatencyEstimate, options::HwBackendKind};

/// Per-cycle metadata passed to an [`HwRenderCallback`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HwCallbackMeta {
    /// Number of audio frames in the active render cycle.
    pub frames: usize,
    /// Active hardware sample rate in Hz.
    pub sample_rate_hz: u32,
    /// Number of interleaved input channels (`0` when output-only).
    pub input_channels: usize,
    /// Number of interleaved output channels.
    pub output_channels: usize,
    /// Monotonic audio callback cycle index starting at `0`.
    pub cycle_index: u64,
    /// Cumulative xruns observed by the driver up to this cycle.
    pub xrun_count: u64,
}

/// Real-time audio render callback invoked directly inside the OS audio callback
/// or dedicated pinned real-time driver thread (never on an async thread pool).
///
/// Arguments:
/// - `output`: interleaved `f32` output buffer of length `meta.frames * meta.output_channels`
/// - `input`: optional interleaved `f32` hardware capture buffer of length
///   `meta.frames * meta.input_channels`
/// - `meta`: frame count, sample rate, channel counts, cycle index, and xrun counter
pub trait HwRenderCallback:
    FnMut(&mut [f32], Option<&[f32]>, HwCallbackMeta) + Send + 'static
{
}

impl<F> HwRenderCallback for F where
    F: FnMut(&mut [f32], Option<&[f32]>, HwCallbackMeta) + Send + 'static
{
}

/// Unified hardware audio backend driver interface.
///
/// Implementations drive [`crate::AudioThreadState::process`] (via [`HwRenderCallback`])
/// directly inside the native OS audio callback or a dedicated RT-promoted OS thread,
/// expose lock-free xrun and latency reporting, and support clean, leak-free shutdown via
/// [`Self::stop_signaller`] and [`Self::stop`].
pub trait HwDriver: fmt::Debug + Send {
    /// Returns the active concrete backend kind.
    #[must_use]
    fn backend_kind(&self) -> HwBackendKind;

    /// Returns the negotiated hardware sample rate in Hz.
    #[must_use]
    fn sample_rate(&self) -> u32;

    /// Returns the negotiated callback period size in frames.
    #[must_use]
    fn period_frames(&self) -> u32;

    /// Returns the negotiated hardware capture channel count (`0` in output-only mode).
    #[must_use]
    fn input_channels(&self) -> u16;

    /// Returns the negotiated hardware playback channel count.
    #[must_use]
    fn output_channels(&self) -> u16;

    /// Returns the cumulative count of audio underruns/overruns since stream start.
    #[must_use]
    fn xrun_count(&self) -> u64;

    /// Returns the deterministic latency estimate for this active stream.
    #[must_use]
    fn latency_estimate(&self) -> HwLatencyEstimate;

    /// Returns a shared atomic stop flag that interrupts blocking hardware waits promptly.
    #[must_use]
    fn stop_signaller(&self) -> Arc<AtomicBool>;

    /// Stops audio streaming and joins/releases all underlying OS resources cleanly.
    fn stop(&mut self);
}
