//! Event types for the audio engine.
//!
//! Defines MIDI events, clock/timing events, and tracker-style
//! event representations used throughout the processing pipeline.

/// Clock and timing events (bar, beat, tick).
pub mod clock;
/// MIDI event types (note on/off, CC, pitch bend, etc.).
pub mod midi;
/// Allocation-free `no_std` MIDI Polyphonic Expression (MPE) v1.1 RPN state machine and voice router.
pub mod mpe;
/// MIDI byte-stream parser.
pub mod parser;
/// Retro / tracker-style event representation.
pub mod retro;
/// Event module tests.
#[cfg(test)]
mod tests;
/// Unified event envelope combining MIDI and clock events.
pub mod unified;

pub use clock::*;
pub use midi::*;
pub use mpe::*;
pub use parser::*;
pub use retro::*;
pub use unified::*;
