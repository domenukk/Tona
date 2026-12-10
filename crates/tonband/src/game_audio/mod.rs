//! AAA game-audio runtime primitives (`#![no_std]` + `alloc`, zero audio-thread allocations).
//!
//! Designed for game engines using `.tona` (`tonalang` + `tonband`) as their single audio SSoT:
//! - [`adaptive`]: wait-free `rtrb` beat/bar-quantized stem transitions, parameter ramps, and SIMD
//!   `wide::f32x4` stereo stem summing
//! - [`hdr_voices`]: HDR sliding dynamic-range loudness windowing (paired with `LoudnessMeter` and
//!   `TruePeakMaximizerNode`) and perceptual priority voice-stealing / virtualization
//! - Re-exports SIMD 3D spatial acoustics (ISO 9613-1 air absorption, dynamic occlusion/cabin-seal
//!   LPF, 343 m/s Hermite propagation delay, Woodworth HRTF binaural decoding) and pre-computed
//!   partitioned FFT convolution IR swaps (`feature = "convolution-ir"`).

pub mod adaptive;
pub mod hdr_voices;

pub use adaptive::{
    AdaptiveCommand, AdaptiveStemBus, ParamAutomationCommand, QuantizeGrid, RampCurve,
    StemTransitionCommand, accumulate_ramped_simd, accumulate_scaled_simd,
};
pub use hdr_voices::{
    HdrLoudnessWindow, HdrWindowConfig, PerceptualVoiceAllocator, StealPolicy, VoiceAllocOutcome,
    VoiceCategoryId, VoiceDescriptor, VoiceHandle, VoiceLifecycle, perceptual_prominence_score,
};

#[cfg(feature = "convolution-ir")]
pub use crate::dsp::convolution_ir::{
    CONV_BLOCK_SIZE, CONV_FFT_SIZE, ConvolutionSwapRequest, DEFAULT_IR_SWAP_CROSSFADE_SAMPLES,
    MAX_IR_LEN, MAX_PARTITIONS, PartitionedIr, RoomIrSpec, simd_complex_mac,
};
pub use crate::dsp::spatial_acoustics::{
    AtmosphereConditions, BinauralHrtfDecoder, BinauralPanCoeffs, FoaEncoder, FoaSample,
    ISO9613_REF_PRESSURE_KPA, Iso9613AirFilter, OcclusionCabinFilter, Quaternion3D,
    SPEED_OF_SOUND_MPS, Spatial3dProcessor, SpatialBatchInputX4, SpatialBatchOutputX4,
    SpatialListenerFrame, SpatialPosition3D, SpatialVoicePose, SpeedOfSoundDelay,
    compute_spatial_batch_x4, iso9613_absorption_db_per_m, iso9613_equivalent_lpf_hz,
};
