/// Audio analysis utilities (spectral, peak, RMS).
pub mod analysis;
/// AI-assisted arrangement suggestions.
#[cfg(feature = "all_modules")]
pub mod arrangement_assistant;
/// Real-time beat and transient detection.
pub mod beat_detector;
/// Biquad (IIR) filter implementations.
pub mod biquad;
/// Eight-point polynomial BLEP residual shared by every anti-aliased oscillator.
pub mod blep;
/// BPM detection and tempo analysis.
pub mod bpm;
/// Pre-computed partitioned FFT impulse responses and SIMD complex MAC (`convolution-ir`).
#[cfg(feature = "convolution-ir")]
pub mod convolution_ir;
/// Finite impulse response filter.
pub mod fir;
/// Musical key detection (Krumhansl-Schmuckler algorithm).
pub mod key_detection;
/// Micro-FFT wrapper for small-window spectral analysis.
pub mod microfft_wrapper;
/// AI-assisted mixing level suggestions.
#[cfg(feature = "all_modules")]
pub mod mixing_assistant;
/// Timbre and harmonic content generation.
pub mod timbre_generation;
/// Phase-vocoder time stretching / pitch shifting.
pub mod time_stretch;
/// Waveform and spectrum visualization data.
pub mod visualization;
/// Formant & glottal-pulse vocal synthesizer with optional ferrisLM backend.
pub mod vocal_synth;

/// Bitcrusher (sample-rate / bit-depth reduction).
pub mod bitcrush;
/// Chorus effect (multi-voice detuned delay).
pub mod chorus;
/// Multi-band frequency crossover splitter.
pub mod crossover;
/// Delay line primitives.
pub mod delay;
/// Denormal float flushing utilities.
pub mod denormal;
/// DJ-style resonant filter.
pub mod dj_filter;
/// Drum synthesis helpers.
pub mod drums;
/// ADSR and custom envelope generators.
pub mod envelope;
/// Variable-slope DAHDSR envelope generator with loop modes.
pub mod envelope_dahdsr;
pub mod envelope_follower;
/// State-variable and ladder filter primitives.
pub mod filter;
/// Implicit TPT 4-stage coupled Diode Ladder (TB-303/VCS3) filter kernel.
pub mod filter_diode;
/// Implicit TPT Korg-35 (MS-20) 2-pole Sallen-Key filter kernel.
pub mod filter_korg35;
/// Shared ITU-R BS.1770 / EBU R128 K-weighting filter (sample-rate adaptive).
pub mod k_weighting;
pub mod lookahead_envelope;
/// Constant-memory BS.1770 gating / EBU Tech 3342 loudness-range histogram.
pub mod loudness_histogram;
/// Constant-memory BS.1770 / EBU R128 loudness meter (momentary, short-term, integrated, LRA).
pub mod loudness_meter;
/// Fast math approximations (sin, cos, tanh, etc.).
pub mod math;
/// Extended math utilities and trait helpers.
pub mod math_ext;
/// Shared MIDI note-on parsing helpers for physical-modeling modules.
pub mod midi_helpers;
/// Mixing utilities (gain, pan, stereo sum).
pub mod mixing;
/// Multi-segment envelope generator (MSEG).
pub mod mseg;
pub mod mtdm;
/// Noise generators (white, pink, brown).
pub mod noise;
/// Core oscillator implementations (saw, square, sine, etc.).
pub mod oscillator;
/// Instrument-role classification and kick-referenced default mix gains.
pub mod roles;
/// Global DSP settings (sample rate, block size).
pub mod settings;
/// SIMD vector kernels and 4-way unrolled buffer acceleration.
pub mod simd;
/// Windowed-sinc anti-aliased sample interpolation and MIP-map pyramid.
pub mod sinc_interp;
/// Parameter smoothing (one-pole low-pass).
pub mod smoother;
/// Alternative smoothing strategies.
pub mod smoothing;
/// 3D Spatial acoustics, orbit dynamics, and Doppler processing.
pub mod spatial_acoustics;
/// Spectral de-masking for mix clarity.
pub mod spectral_demask;
/// FFT-based spectrum analysis.
pub mod spectrum;
/// Zero-allocation sample-accurate sub-block event slicer.
pub mod sub_block_slicer;
/// Tremolo (amplitude modulation) effect.
pub mod tremolo;
pub mod true_peak;
/// Shared configurable velocity modulation matrix.
pub mod velocity_matrix;
/// 4-level multi-channel RGB spectral mipmap waveform pyramid.
pub mod waveform_pyramid;
/// Implicit TPT/ZDF 4-pole transistor ladder filter kernel.
pub mod zdf_ladder;

#[cfg(test)]
mod dsp_correctness_tests;

#[cfg(feature = "all_modules")]
pub use beat_detector::*;
pub use bitcrush::*;
pub use chorus::*;
pub use crossover::*;
pub use delay::*;
pub use denormal::*;
pub use drums::*;
pub use envelope::*;
pub use envelope_follower::*;
pub use filter::*;
pub use k_weighting::*;
pub use math::*;
pub use math_ext::*;
pub use mixing::*;
pub use mseg::*;
pub use noise::*;
pub use oscillator::*;
pub use roles::*;
pub use settings::*;
pub use simd::*;
pub use smoother::*;
pub use spatial_acoustics::*;
pub use spectral_demask::*;
pub use spectrum::*;
pub use tremolo::*;

pub use crate::stem_separation::*;

/// Portable Euclidean remainder for `f32`.
///
/// Equivalent to `f32::rem_euclid` (available in `std`) but also works
/// in `no_std` environments without importing `num_traits::Euclid`.
#[inline]
#[must_use]
pub fn rem_euclid_f32(lhs: f32, rhs: f32) -> f32 {
    let m = rhs.abs();
    if lhs.is_nan() || rhs.is_nan() || lhs.is_infinite() || m == 0.0 {
        return f32::NAN;
    }
    if m.is_infinite() {
        return if lhs < 0.0 { f32::INFINITY } else { lhs };
    }
    if lhs >= 0.0 {
        if lhs < m {
            return lhs;
        }
        if lhs < m + m {
            return lhs - m;
        }
    } else if lhs >= -m {
        let wrapped = lhs + m;
        return if wrapped >= m { 0.0 } else { wrapped };
    }
    let q = (lhs / m).fast_floor();
    let r = lhs - q * m;
    if r < 0.0 {
        r + m
    } else if r >= m {
        r - m
    } else {
        r
    }
}

/// Portable Euclidean remainder for `f64`.
///
/// Equivalent to `f64::rem_euclid` (available in `std`) but also works
/// in `no_std` environments without importing `num_traits::Euclid`.
#[inline]
#[must_use]
pub fn rem_euclid_f64(lhs: f64, rhs: f64) -> f64 {
    let r = lhs % rhs;
    if r < 0.0 { r + rhs.abs() } else { r }
}
