//! Shared test utilities for audio engine tests.
//!
//! Provides common helpers for constructing sine-wave audio buffers
//! and [`ProcessContext`] instances, eliminating copy-pasted boilerplate
//! across module test suites.

use crate::graph::{AudioBuffer, AudioBufferPool, ProcessContext};

/// Default sample rate used by [`make_context`].
pub const DEFAULT_SAMPLE_RATE: f64 = 44100.0;

/// Generates a mono sine-wave [`AudioBuffer`] at the given frequency.
///
/// Amplitude defaults to 1.0 and channel count to 1.
/// Use [`sine_buffer_with`] for full control over amplitude and channels.
pub fn sine_buffer(
    pool: &mut AudioBufferPool,
    freq: f32,
    frames: usize,
    sample_rate: f64,
) -> AudioBuffer {
    sine_buffer_with(pool, freq, 1.0, frames, 1, sample_rate)
}

/// Generates a sine-wave [`AudioBuffer`] with explicit amplitude and channel count.
///
/// The same sine value is written identically to every channel in each frame.
pub fn sine_buffer_with(
    pool: &mut AudioBufferPool,
    freq: f32,
    amplitude: f32,
    frames: usize,
    channels: usize,
    sample_rate: f64,
) -> AudioBuffer {
    let mut buf = pool.get_audio_buffer(frames, channels);
    let raw = buf.as_raw_mut();
    for i in 0..frames {
        let t = i as f32 / sample_rate as f32;
        let val = (core::f32::consts::TAU * freq * t).sin() * amplitude;
        for ch in 0..channels {
            raw[i * channels + ch] = val;
        }
    }
    buf
}

/// Creates a [`ProcessContext`] with the given channel count and sample rate.
#[must_use]
pub fn make_context(channels: usize, sample_rate: f64) -> ProcessContext<'static> {
    ProcessContext {
        sample_rate,
        channels,
        ..ProcessContext::default()
    }
}
