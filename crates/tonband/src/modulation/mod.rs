//! Universal Bitwig-Style Modulation Matrix, LFOs, and MSEG Curve Envelopes.

pub mod lfo;
pub mod matrix;
pub mod mseg;

pub use lfo::{LfoModulator, LfoWaveform, SyncSubdivision};
pub use matrix::{
    MAX_MODULATION_ROUTES, MacroTargetSpec, ModArcTelemetry, ModRoute, ModSourceId, ModTargetId,
    ModulationMatrix, decode_mid_side, encode_mid_side,
};
pub use mseg::{CurveEnvelopeModulator, MsegLoopMode, MsegPoint};
