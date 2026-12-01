//! Buffer types for audio, automation, and MIDI data.
//!
//! This module provides [`AudioBuffer`] for interleaved multi-channel audio,
//! [`AutomationBuffer`] for single-channel dense automation data, and the
//! [`AudioBufferExt`] trait for ergonomic `Option<AudioBuffer>` handling.

/// Core [`AudioBuffer`] type for interleaved multi-channel audio data.
pub mod audio_buffer;
/// [`AutomationBuffer`] — single-channel dense automation data.
pub mod automation_buffer;

// Re-export all public items for backward compatibility.
pub use audio_buffer::{AudioBuffer, AudioBufferExt};
pub use automation_buffer::AutomationBuffer;

#[cfg(test)]
mod extended_tests;

#[cfg(test)]
mod tests;
