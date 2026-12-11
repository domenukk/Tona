//! AAA game-audio runtime primitives (`#![no_std]` + `alloc`, zero audio-thread allocations).
//!
//! Designed for game engines using `.tona` (`tonalang` + `tonband`) as their single audio SSoT:
//! - [`crate::game_audio::adaptive`]: wait-free `rtrb` beat/bar-quantized stem transitions,
//!   parameter ramps, and SIMD `wide::f32x4` stereo stem summing
//! - [`crate::game_audio::hdr_voices`]: HDR sliding dynamic-range loudness windowing (paired with
//!   `LoudnessMeter` and `TruePeakMaximizerNode`) and perceptual priority voice-stealing /
//!   virtualization
//! - `stereo_convolution` (`feature = "convolution-ir"`): stereo `Fft512` (`5.33 ms`) overlap-add
//!   partitioned convolution reverb, shared `StereoPresetBank`, and dual-slot equal-power
//!   `StereoConvolutionCrossfader`
//! - `swar_aux_bus` (`target_has_atomic = "64"`): lock-free multi-producer SWAR `Q9.22` stereo aux
//!   send/return ring with `0.25x–4.0x` fractional speed-matched resampling
//! - [`crate::game_audio::simd_filters`]: portable `wide::f32x4` Padé `[7/6]` `fast_tanh_f32x4`,
//!   `soft_knee_limit_f32x4`, 4-lane Cytomic TPT [`crate::game_audio::SimdSvf4`], phase-matched
//!   `LR4` [`crate::game_audio::StereoEllipticalMonoizer`],
//!   [`crate::game_audio::StereoMasterStage`], and [`crate::game_audio::TrackingNotchBank4`]
//! - [`crate::game_audio::psola_engine`]: zero-allocation formant-preserving Pitch-Synchronous
//!   Overlap-Add (`PSOLA`) combustion engine synthesizer with compact swap-remove grain pool
//! - [`crate::game_audio::speech_envelope`]: 4-band `wide::f32x4` SIMD cascaded RBJ speech
//!   spectral envelope, 8-viseme classification, and `ARKit` mouth-shape projection
//! - [`crate::game_audio::contact_foley`]: rigid-body contact manifold scrape/roll kinematics,
//!   persistent hysteretic pair tracker, and seamless procedural loop synthesis
//! - [`crate::game_audio::room_acoustics`]: multi-portal UTD diffraction, warped-DoA stereo
//!   panning, and Single-Winner [`crate::game_audio::ProximityDominanceMixer`]
//! - Re-exports SIMD 3D spatial acoustics (ISO 9613-1 air absorption, dynamic occlusion/cabin-seal
//!   LPF, 343 m/s Hermite propagation delay, Woodworth HRTF binaural decoding) and mono partitioned
//!   FFT convolution IR swaps (`feature = "convolution-ir"`).

pub mod adaptive;
pub mod contact_foley;
pub mod hdr_voices;
pub mod psola_engine;
pub mod room_acoustics;
pub mod simd_filters;
pub mod speech_envelope;
#[cfg(feature = "convolution-ir")]
pub mod stereo_convolution;
#[cfg(target_has_atomic = "64")]
pub mod swar_aux_bus;

pub use adaptive::{
    AdaptiveCommand, AdaptiveStemBus, ParamAutomationCommand, QuantizeGrid, RampCurve,
    StemTransitionCommand, accumulate_ramped_simd, accumulate_scaled_simd,
};
pub use contact_foley::{
    CONTACT_CLEAR_LOWPASS_HZ, CONTACT_LOOP_TARGET_PEAK, CONTACT_MIN_LOWPASS_HZ,
    CONTACT_MIN_NORMAL_IMPULSE_NS, CONTACT_RELEASE_HOLD_SECS, ContactFoleyMotion,
    ContactFoleySnapshot, ContactFoleyTracker, ContactManifoldInput, ContactMotionKind,
    ContactPairKey, ContactSurfaceProfile, ContactTextureKind, MAX_TRACKED_CONTACT_PAIRS,
    ROLL_MIN_ANG_VEL_RAD_S, SCRAPE_MIN_SLIP_MPS, classify_contact_motion,
    synthesize_contact_texture_loop,
};
pub use hdr_voices::{
    HdrLoudnessWindow, HdrWindowConfig, PerceptualVoiceAllocator, StealPolicy, VoiceAllocOutcome,
    VoiceCategoryId, VoiceDescriptor, VoiceHandle, VoiceLifecycle, perceptual_prominence_score,
};
pub use psola_engine::{
    EngineDamageState, PSOLA_DEFAULT_SAMPLE_RATE_HZ, PSOLA_GRAIN_TABLE_LEN,
    PSOLA_MAX_ACTIVE_GRAINS, PSOLA_OUTPUT_CEILING, PsolaDriveParams, PsolaEnginePreset,
    PsolaEngineSpec, PsolaEngineSynth,
};
pub use room_acoustics::{
    AcousticPortal, AcousticPropagationKind, CLEAR_DIFFRACTION_LOWPASS_HZ,
    DEFAULT_PROXIMITY_MAX_RADIUS_M, DEFAULT_PROXIMITY_PRIMARY_DB, DEFAULT_PROXIMITY_REF_DISTANCE_M,
    DEFAULT_PROXIMITY_SECONDARY_DB, DEFAULT_PROXIMITY_SLEW_TAU_SECS, DOPPLER_PITCH_MAX,
    DOPPLER_PITCH_MIN, DiffractionPathResult, MAX_WALL_OCCLUSION_DB, MIN_DIFFRACTION_LOWPASS_HZ,
    ProximityDominanceMixer, ProximityEmitterInput, ProximityMixConfig, ProximityMixOutput,
    clamped_portal_anchor, combine_occlusion_lowpass_hz, compute_diffraction_lowpass_hz,
    compute_distance_attenuation, compute_warped_stereo_pan, evaluate_portal_diffraction,
    score_diffraction_waypoint,
};
pub use simd_filters::{
    AIR_ANTI_ALIAS_CUTOFF_HZ, ComplexPhasor, DEFAULT_STEREO_WIDTH_DIMENSION_MIX,
    ELLIPTICAL_SIDE_BROADCAST_TRIM, ELLIPTICAL_SUBBASS_MONO_HZ,
    STEREO_MASTER_DEFAULT_SAMPLE_RATE_HZ, STEREO_WIDTH_HIGHPASS_HZ, SimdSvf4,
    StereoEllipticalMonoizer, StereoMasterStage, TrackingNotchBank4, fast_tanh_f32x4,
    fast_tanh_pade76, soft_knee_limit_f32x4,
};
pub use speech_envelope::{
    MouthShapeWeights, SPEECH_ATTACK_TAU_SECS, SPEECH_ENVELOPE_SAMPLE_RATE_HZ,
    SPEECH_RELEASE_TAU_SECS, SpeechBandAnalyzer, SpeechEnvelopeSnapshot, SpeechViseme,
    classify_speech_viseme, project_mouth_shapes,
};
#[cfg(feature = "convolution-ir")]
pub use stereo_convolution::{
    PrecomputedStereoIr, STEREO_CONV_CROSSFADE_MS, STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ,
    STEREO_CONV_DEFAULT_WET_MIX, STEREO_CONV_FFT_SIZE, STEREO_CONV_MAX_PARTITIONS,
    STEREO_CONV_MAX_SAMPLE_RATE_HZ, STEREO_CONV_MIN_SAMPLE_RATE_HZ, STEREO_CONV_PARTITION_FRAMES,
    StereoConvolutionCrossfader, StereoFrame, StereoImpulseResponse, StereoIrPreset,
    StereoPartitionedReverb, StereoPresetBank, synthesize_stereo_ir,
};
#[cfg(target_has_atomic = "64")]
pub use swar_aux_bus::{
    SWAR_AUX_BLOCK_FRAMES, SWAR_AUX_RING_FRAMES, SwarAuxSendState, SwarStereoAuxBus,
    pack_stereo_q22, unpack_stereo_q22,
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
