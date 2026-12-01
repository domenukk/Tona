//! Ergonomic prelude for embedding the `Tona` compiler, formatter, offline renderer, and
//! live-coding [`AudioRuntime`] in Rust applications, tools, and games.
//!
//! # Examples
//!
//! ```
//! use tonalang::prelude::*;
//!
//! let script = r#"
//! bpm: 124
//! lead = PolySynth(waveform: #saw, cutoff: 1.8khz)
//! #loop 1bar {
//!     lead [C4 Eb4 G4 Bb4]
//! }
//! song {
//!     #loop
//! }
//! "#;
//!
//! let rendered = render_script(script, 48_000.0, Some(0.25))?;
//! let wav_bytes = rendered.to_wav16_bytes()?;
//! assert_eq!(&wav_bytes[..4], b"RIFF");
//!
//! let mut player = AudioRuntime::from_script(script, 48_000.0)?;
//! let mut callback = [0.0_f32; 512];
//! assert_eq!(player.render_interleaved_into(&mut callback), 256);
//! # Ok::<(), ScriptError>(())
//! ```

#[cfg(feature = "std")]
pub use crate::audio_engine_bridge::{register_custom_module, unregister_custom_module};
pub use crate::{
    AudioRuntime, CompileResult, Diagnostic, DiagnosticCode, RenderedAudio, ScriptError, compile,
    format_script, parse_script, render_script, render_script_flac16, render_script_wav16,
};
