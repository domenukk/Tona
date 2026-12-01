//! Strongly-typed crate error enum for `tonband_wasm` (`AGENTS.md` §5).

use wasm_bindgen::JsValue;

/// Crate-level error type for fallible encoding, compilation, scrubbing, and graph SDK operations.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TonbandWasmError {
    /// Requested FLAC `bits_per_sample` is outside FLAC's supported `8 | 16 | 24` domain.
    #[error("Unsupported FLAC bits_per_sample {0} (expected 8, 16, or 24)")]
    InvalidFlacBitDepth(u32),

    /// Requested sample rate is `0` or exceeds `flacenc`'s verified `STREAMINFO` ceiling (`96000` Hz).
    #[error("Invalid audio sample_rate {0} Hz (expected 1..=96000 Hz)")]
    InvalidSampleRateHz(u32),

    /// `flacenc` verification, frame encoding, or bitstream output failed.
    #[error("FLAC encoding failed: {0}")]
    FlacEncoding(String),

    /// Unrecognized momentary performance punch-in FX slug.
    #[error("Unknown PunchInFxKind slug '{0}'")]
    InvalidPunchInSlug(String),

    /// Invalid offline render duration or sample rate parameter.
    #[error("Invalid offline render configuration: {0}")]
    InvalidRenderConfig(String),

    /// `Tona` compilation failed with one or more syntax/semantic errors.
    #[error("Tona compilation failed: {0}")]
    ScriptCompile(String),

    /// Byte-span scrub or `#tag` edit rejected an out-of-bounds or mid-token span.
    #[error("Invalid Tona source span edit: {0}")]
    InvalidSourceSpan(String),

    /// JSON serialization or UTF-8 validation failed.
    #[error("JSON serialization failed: {0}")]
    Serialization(String),
}

impl From<TonbandWasmError> for JsValue {
    fn from(err: TonbandWasmError) -> Self {
        Self::from_str(&err.to_string())
    }
}
