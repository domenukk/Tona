//! Zero-allocation stereo `Fft512` (`256`-frame = `5.33 ms` @ `48 kHz`) overlap-add partitioned
//! convolution reverb with pre-computed [`StereoPresetBank`] and click-free equal-power
//! [`StereoConvolutionCrossfader`].
//!
//! Complements [`crate::dsp::convolution_ir`] (`Fft1024` mono overlap-save) for low-latency
//! game-engine early/mid acoustic reflections (`Tunnel`, `Cathedral`, `Alley`, `Cabin`) with
//! sample-rate-scaled partitions up to `192 kHz`, zero audio-thread heap allocations or FFTs, and
//! zero `unsafe`.

pub mod crossfader;

use alloc::{boxed::Box, sync::Arc, vec, vec::Vec};
#[cfg(feature = "std")]
use std::sync::OnceLock;

pub use crossfader::{STEREO_CONV_CROSSFADE_MS, StereoConvolutionCrossfader};
use fast_rands::{Rand, StdRand};
use num_complex::Complex;
use wide::f32x4;

use crate::dsp::{
    convolution_ir::simd_complex_mac,
    microfft_wrapper::{Fft512, FftImpl},
    simd as tb_simd,
};

/// Input/output block partition length in stereo frames (`256` frames = `5.33 ms` @ `48 kHz`).
pub const STEREO_CONV_PARTITION_FRAMES: usize = 256;

/// Zero-padded FFT size (`512`) for exact linear overlap-add convolution without circular aliasing.
pub const STEREO_CONV_FFT_SIZE: usize = STEREO_CONV_PARTITION_FRAMES * 2;

/// Maximum number of `256`-frame IR partitions (`32` = `8,192` frames = `170.7 ms` @ `48 kHz`).
pub const STEREO_CONV_MAX_PARTITIONS: usize = 32;

/// Canonical reference sample rate (`48 kHz`) for shared preset banks and partition counts.
pub const STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ: f32 = 48_000.0;

/// Minimum clamped sample rate in Hz (`8 kHz`).
pub const STEREO_CONV_MIN_SAMPLE_RATE_HZ: f32 = 8_000.0;

/// Maximum clamped sample rate in Hz (`192 kHz`).
pub const STEREO_CONV_MAX_SAMPLE_RATE_HZ: f32 = 192_000.0;

/// Default convolution wet-mix level when constructed.
pub const STEREO_CONV_DEFAULT_WET_MIX: f32 = 0.30;

/// Tolerance in Hz below which a `48 kHz` request reuses the shared static preset bank.
pub(crate) const CANONICAL_48K_EPS_HZ: f32 = 0.5;

const DENORMAL_FLOOR: f32 = 1.0e-20;
const IR_DIFFUSE_TAIL_GAIN: f32 = 0.38;
const IR_TARGET_RMS_ENERGY: f32 = 0.55;
const IR_MIN_ENERGY_EPS: f32 = 1.0e-8;
const IR_MIN_DECAY_TAU_SECS: f32 = 1.0e-3;
const UNIT_24BIT_SCALE: f32 = 1.0 / 16_777_216.0;
const TUNNEL_IR_SEED: u64 = 0x51A7_E001_0000_0101;
const CATHEDRAL_IR_SEED: u64 = 0x51A7_E002_0000_0202;
const ALLEY_IR_SEED: u64 = 0x51A7_E003_0000_0303;
const CABIN_IR_SEED: u64 = 0x51A7_E004_0000_0404;

#[cfg(feature = "std")]
static SHARED_48K_STEREO_BANK: OnceLock<Arc<StereoPresetBank>> = OnceLock::new();

/// Stereo sample pair produced by single-frame processing.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StereoFrame {
    /// Left channel sample.
    pub left: f32,
    /// Right channel sample.
    pub right: f32,
}

/// Calibrated procedural acoustic impulse-response presets for [`StereoPartitionedReverb`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u8)]
pub enum StereoIrPreset {
    /// Enclosed rock/concrete road tunnel with dense specular wall slaps.
    #[default]
    Tunnel = 0,
    /// Large vaulted stone cathedral or high-bay hall with wide stereo reflections.
    Cathedral = 1,
    /// Narrow urban street canyon with rapid lateral flutter echoes.
    Alley = 2,
    /// Compact automotive interior cabin with tightly damped close-field reflections.
    Cabin = 3,
}

impl StereoIrPreset {
    /// Ordered list of all four calibrated presets.
    pub const ALL: [Self; 4] = [Self::Tunnel, Self::Cathedral, Self::Alley, Self::Cabin];

    /// Stable `snake_case` diagnostic name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tunnel => "tunnel",
            Self::Cathedral => "cathedral",
            Self::Alley => "alley",
            Self::Cabin => "cabin",
        }
    }

    /// Number of `256`-frame partitions synthesized at `<= 48 kHz`.
    #[must_use]
    pub const fn partition_count(self) -> usize {
        match self {
            Self::Tunnel => 28,
            Self::Cathedral => 32,
            Self::Alley => 14,
            Self::Cabin => 4,
        }
    }

    /// Sample-rate-scaled partition count (`<= STEREO_CONV_MAX_PARTITIONS`), preserving exact
    /// [`Self::partition_count`] at `<= 48 kHz` and scaling proportionally at `96–192 kHz` so early
    /// reflection taps are not truncated.
    #[must_use]
    pub fn partition_count_for_sample_rate(self, sample_rate_hz: f32) -> usize {
        let sr = sanitize_sample_rate(sample_rate_hz);
        let base = self.partition_count();
        if sr <= STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ + CANONICAL_48K_EPS_HZ {
            return base;
        }
        let ratio = f64::from(sr) / f64::from(STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ);
        let scaled = libm::ceil((base as f64) * ratio);
        (scaled as usize).clamp(1, STEREO_CONV_MAX_PARTITIONS)
    }

    /// Exponential early-decay time constant in seconds.
    #[must_use]
    pub const fn decay_tau_secs(self) -> f32 {
        match self {
            Self::Tunnel => 0.145,
            Self::Cathedral => 0.195,
            Self::Alley => 0.068,
            Self::Cabin => 0.016,
        }
    }

    /// Diffuse-tail low-pass damping cutoff frequency in Hz (scaled per `sample_rate_hz`).
    #[must_use]
    pub const fn damping_cutoff_hz(self) -> f32 {
        match self {
            Self::Tunnel => 4_200.0,
            Self::Cathedral => 3_150.0,
            Self::Alley => 6_200.0,
            Self::Cabin => 2_100.0,
        }
    }

    /// One-pole low-pass damping coefficient in `(0.0, 1.0]` calibrated for `sample_rate_hz`.
    #[must_use]
    pub fn damping_alpha_for_sample_rate(self, sample_rate_hz: f32) -> f32 {
        let sr = sanitize_sample_rate(sample_rate_hz);
        (1.0 - libm::expf(-core::f32::consts::TAU * self.damping_cutoff_hz() / sr)).clamp(0.02, 1.0)
    }

    /// One-pole low-pass damping coefficient at `48 kHz`.
    #[must_use]
    pub fn damping_alpha(self) -> f32 {
        self.damping_alpha_for_sample_rate(STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ)
    }

    /// Deterministic PRNG seed for reproducible stereo decorrelation.
    #[must_use]
    const fn seed(self) -> u64 {
        match self {
            Self::Tunnel => TUNNEL_IR_SEED,
            Self::Cathedral => CATHEDRAL_IR_SEED,
            Self::Alley => ALLEY_IR_SEED,
            Self::Cabin => CABIN_IR_SEED,
        }
    }
}

/// Time-domain stereo impulse response padded to an exact multiple of [`STEREO_CONV_PARTITION_FRAMES`].
#[derive(Debug, Clone, PartialEq)]
pub struct StereoImpulseResponse {
    /// Left channel IR samples.
    pub left: Vec<f32>,
    /// Right channel IR samples.
    pub right: Vec<f32>,
    /// Sample rate in Hz at which this IR was synthesized.
    pub sample_rate_hz: f32,
    /// Number of `256`-frame partitions (`<= STEREO_CONV_MAX_PARTITIONS`).
    pub partition_count: usize,
}

#[derive(Clone, Copy)]
struct EarlyTapSpec {
    delay_ms: f32,
    gain_l: f32,
    gain_r: f32,
}

const TUNNEL_TAPS: [EarlyTapSpec; 10] = [
    EarlyTapSpec {
        delay_ms: 4.2,
        gain_l: 0.72,
        gain_r: -0.64,
    },
    EarlyTapSpec {
        delay_ms: 9.7,
        gain_l: -0.58,
        gain_r: 0.66,
    },
    EarlyTapSpec {
        delay_ms: 17.3,
        gain_l: 0.52,
        gain_r: 0.44,
    },
    EarlyTapSpec {
        delay_ms: 26.8,
        gain_l: -0.44,
        gain_r: -0.49,
    },
    EarlyTapSpec {
        delay_ms: 38.5,
        gain_l: 0.39,
        gain_r: -0.35,
    },
    EarlyTapSpec {
        delay_ms: 53.1,
        gain_l: -0.33,
        gain_r: 0.37,
    },
    EarlyTapSpec {
        delay_ms: 71.4,
        gain_l: 0.28,
        gain_r: -0.26,
    },
    EarlyTapSpec {
        delay_ms: 94.6,
        gain_l: -0.23,
        gain_r: 0.25,
    },
    EarlyTapSpec {
        delay_ms: 118.2,
        gain_l: 0.19,
        gain_r: -0.18,
    },
    EarlyTapSpec {
        delay_ms: 139.0,
        gain_l: -0.14,
        gain_r: 0.15,
    },
];

const CATHEDRAL_TAPS: [EarlyTapSpec; 10] = [
    EarlyTapSpec {
        delay_ms: 11.4,
        gain_l: 0.65,
        gain_r: 0.42,
    },
    EarlyTapSpec {
        delay_ms: 19.8,
        gain_l: -0.46,
        gain_r: 0.68,
    },
    EarlyTapSpec {
        delay_ms: 31.2,
        gain_l: 0.54,
        gain_r: -0.51,
    },
    EarlyTapSpec {
        delay_ms: 46.7,
        gain_l: -0.48,
        gain_r: -0.45,
    },
    EarlyTapSpec {
        delay_ms: 63.5,
        gain_l: 0.41,
        gain_r: 0.44,
    },
    EarlyTapSpec {
        delay_ms: 82.9,
        gain_l: -0.36,
        gain_r: 0.39,
    },
    EarlyTapSpec {
        delay_ms: 103.4,
        gain_l: 0.32,
        gain_r: -0.34,
    },
    EarlyTapSpec {
        delay_ms: 125.1,
        gain_l: -0.27,
        gain_r: 0.29,
    },
    EarlyTapSpec {
        delay_ms: 147.8,
        gain_l: 0.22,
        gain_r: -0.24,
    },
    EarlyTapSpec {
        delay_ms: 164.0,
        gain_l: -0.17,
        gain_r: 0.18,
    },
];

const ALLEY_TAPS: [EarlyTapSpec; 8] = [
    EarlyTapSpec {
        delay_ms: 3.1,
        gain_l: 0.78,
        gain_r: -0.34,
    },
    EarlyTapSpec {
        delay_ms: 6.4,
        gain_l: -0.38,
        gain_r: 0.74,
    },
    EarlyTapSpec {
        delay_ms: 11.9,
        gain_l: 0.56,
        gain_r: -0.49,
    },
    EarlyTapSpec {
        delay_ms: 18.2,
        gain_l: -0.44,
        gain_r: 0.51,
    },
    EarlyTapSpec {
        delay_ms: 26.5,
        gain_l: 0.35,
        gain_r: -0.32,
    },
    EarlyTapSpec {
        delay_ms: 36.2,
        gain_l: -0.27,
        gain_r: 0.29,
    },
    EarlyTapSpec {
        delay_ms: 48.7,
        gain_l: 0.20,
        gain_r: -0.21,
    },
    EarlyTapSpec {
        delay_ms: 63.4,
        gain_l: -0.14,
        gain_r: 0.15,
    },
];

const CABIN_TAPS: [EarlyTapSpec; 6] = [
    EarlyTapSpec {
        delay_ms: 0.9,
        gain_l: 0.70,
        gain_r: 0.55,
    },
    EarlyTapSpec {
        delay_ms: 1.8,
        gain_l: -0.48,
        gain_r: 0.62,
    },
    EarlyTapSpec {
        delay_ms: 3.1,
        gain_l: 0.36,
        gain_r: -0.39,
    },
    EarlyTapSpec {
        delay_ms: 5.9,
        gain_l: -0.25,
        gain_r: 0.27,
    },
    EarlyTapSpec {
        delay_ms: 9.2,
        gain_l: 0.16,
        gain_r: -0.18,
    },
    EarlyTapSpec {
        delay_ms: 14.4,
        gain_l: -0.09,
        gain_r: 0.10,
    },
];

#[inline]
#[must_use]
pub(crate) const fn sanitize_finite_zero(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

#[inline]
#[must_use]
pub(crate) const fn sanitize_clamp(x: f32, fallback: f32, lo: f32, hi: f32) -> f32 {
    if x.is_finite() {
        x.clamp(lo, hi)
    } else {
        fallback.clamp(lo, hi)
    }
}

#[inline]
#[must_use]
pub(crate) const fn sanitize_sample_rate(sample_rate_hz: f32) -> f32 {
    sanitize_clamp(
        sample_rate_hz,
        STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ,
        STEREO_CONV_MIN_SAMPLE_RATE_HZ,
        STEREO_CONV_MAX_SAMPLE_RATE_HZ,
    )
}

#[inline]
fn next_bipolar_sample(rng: &mut StdRand) -> f32 {
    let raw = rng.next() >> 40;
    ((raw as f32) * UNIT_24BIT_SCALE) * 2.0 - 1.0
}

const fn preset_taps(preset: StereoIrPreset) -> &'static [EarlyTapSpec] {
    match preset {
        StereoIrPreset::Tunnel => &TUNNEL_TAPS,
        StereoIrPreset::Cathedral => &CATHEDRAL_TAPS,
        StereoIrPreset::Alley => &ALLEY_TAPS,
        StereoIrPreset::Cabin => &CABIN_TAPS,
    }
}

/// Synthesizes a deterministic, DC-free, energy-normalized stereo impulse response off the audio
/// thread using `fast_rands::StdRand` and calibrated incommensurate early taps.
#[must_use]
pub fn synthesize_stereo_ir(preset: StereoIrPreset, sample_rate_hz: f32) -> StereoImpulseResponse {
    let sr = sanitize_sample_rate(sample_rate_hz);
    let partition_count = preset.partition_count_for_sample_rate(sr);
    let len = partition_count * STEREO_CONV_PARTITION_FRAMES;
    let mut left = vec![0.0_f32; len];
    let mut right = vec![0.0_f32; len];

    for tap in preset_taps(preset) {
        let idx = libm::roundf(tap.delay_ms * 1.0e-3 * sr) as usize;
        if let (Some(dl), Some(dr)) = (left.get_mut(idx), right.get_mut(idx)) {
            *dl += tap.gain_l;
            *dr += tap.gain_r;
        }
    }

    let mut rng_l = StdRand::with_seed(preset.seed());
    let mut rng_r = StdRand::with_seed(preset.seed() ^ 0x9E37_79B9_7F4A_7C15);
    let tau = preset.decay_tau_secs().max(IR_MIN_DECAY_TAU_SECS);
    let alpha = preset.damping_alpha_for_sample_rate(sr);
    let inv_sr = 1.0 / sr;
    let mut lp_l = 0.0_f32;
    let mut lp_r = 0.0_f32;

    for (i, (dl, dr)) in left.iter_mut().zip(&mut right).enumerate() {
        let t = (i as f32) * inv_sr;
        let env = libm::expf(-t / tau);
        lp_l += alpha * (next_bipolar_sample(&mut rng_l) - lp_l);
        lp_r += alpha * (next_bipolar_sample(&mut rng_r) - lp_r);
        *dl += lp_l * env * IR_DIFFUSE_TAIL_GAIN;
        *dr += lp_r * env * IR_DIFFUSE_TAIL_GAIN;
    }

    let fade_len =
        (libm::roundf(32.0 * (sr / STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ)) as usize).clamp(16, len);
    remove_dc_taper_and_normalize_energy(&mut left, &mut right, fade_len);
    StereoImpulseResponse {
        left,
        right,
        sample_rate_hz: sr,
        partition_count,
    }
}

fn remove_dc_taper_and_normalize_energy(left: &mut [f32], right: &mut [f32], fade_len: usize) {
    let n = left.len().min(right.len());
    if n == 0 {
        return;
    }
    let inv_n = 1.0 / (n as f64);
    let mean_l = left.iter().map(|&s| f64::from(s)).sum::<f64>() * inv_n;
    let mean_r = right.iter().map(|&s| f64::from(s)).sum::<f64>() * inv_n;
    let fade_start = n.saturating_sub(fade_len);
    let mut energy = 0.0_f64;
    for (i, (dl, dr)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
        let tail_win = if i >= fade_start && fade_len > 0 {
            ((n - 1 - i) as f32) / (fade_len as f32)
        } else {
            1.0
        };
        *dl = (*dl - (mean_l as f32)) * tail_win;
        *dr = (*dr - (mean_r as f32)) * tail_win;
        energy += f64::from(*dl) * f64::from(*dl) + f64::from(*dr) * f64::from(*dr);
    }
    let rms = libm::sqrt(energy * 0.5) as f32;
    if rms > IR_MIN_ENERGY_EPS {
        let scale = IR_TARGET_RMS_ENERGY / rms;
        tb_simd::scale(left, scale);
        tb_simd::scale(right, scale);
    }
}

/// Immutable pre-FFT'd stereo partitioned impulse response shareable across audio threads via [`Arc`].
#[derive(Debug, Clone)]
pub struct PrecomputedStereoIr {
    preset: StereoIrPreset,
    custom_ir: bool,
    sample_rate_hz: f32,
    partitions: usize,
    spec_l: Box<[Complex<f32>]>,
    spec_r: Box<[Complex<f32>]>,
}

impl PrecomputedStereoIr {
    /// Pre-computes forward `512`-point FFT spectra for every `256`-frame partition off-RT.
    #[must_use]
    pub fn from_ir(preset: StereoIrPreset, ir: &StereoImpulseResponse, is_custom: bool) -> Self {
        let zero = Complex::new(0.0_f32, 0.0_f32);
        let sample_rate_hz = sanitize_sample_rate(ir.sample_rate_hz);
        let partitions = ir.partition_count.min(STEREO_CONV_MAX_PARTITIONS);
        let total_bins = partitions * STEREO_CONV_FFT_SIZE;
        let mut spec_l = vec![zero; total_bins].into_boxed_slice();
        let mut spec_r = vec![zero; total_bins].into_boxed_slice();

        for p in 0..partitions {
            let start = p * STEREO_CONV_PARTITION_FRAMES;
            let base = p * STEREO_CONV_FFT_SIZE;
            if let (Some(part_l), Some(part_r)) = (
                spec_l.get_mut(base..base + STEREO_CONV_FFT_SIZE),
                spec_r.get_mut(base..base + STEREO_CONV_FFT_SIZE),
            ) {
                if let Some(src_l) = ir.left.get(start..) {
                    for (dst, &s) in part_l
                        .iter_mut()
                        .take(STEREO_CONV_PARTITION_FRAMES)
                        .zip(src_l)
                    {
                        *dst = Complex::new(sanitize_finite_zero(s), 0.0);
                    }
                }
                if let Some(src_r) = ir.right.get(start..) {
                    for (dst, &s) in part_r
                        .iter_mut()
                        .take(STEREO_CONV_PARTITION_FRAMES)
                        .zip(src_r)
                    {
                        *dst = Complex::new(sanitize_finite_zero(s), 0.0);
                    }
                }
                Fft512::forward(part_l);
                Fft512::forward(part_r);
            }
        }

        Self {
            preset,
            custom_ir: is_custom,
            sample_rate_hz,
            partitions,
            spec_l,
            spec_r,
        }
    }

    /// Returns the preset associated with this precomputed IR.
    #[inline]
    #[must_use]
    pub const fn preset(&self) -> StereoIrPreset {
        self.preset
    }

    /// Returns `true` if built from a caller-supplied custom IR.
    #[inline]
    #[must_use]
    pub const fn is_custom(&self) -> bool {
        self.custom_ir
    }

    /// Returns the clamped sample rate in Hz at which this IR was precomputed.
    #[inline]
    #[must_use]
    pub const fn sample_rate_hz(&self) -> f32 {
        self.sample_rate_hz
    }

    /// Returns the active number of `256`-frame partitions (`<= STEREO_CONV_MAX_PARTITIONS`).
    #[inline]
    #[must_use]
    pub const fn partition_count(&self) -> usize {
        self.partitions
    }

    #[inline]
    #[must_use]
    fn left_partition(&self, p: usize) -> Option<&[Complex<f32>]> {
        let base = p.checked_mul(STEREO_CONV_FFT_SIZE)?;
        self.spec_l.get(base..base + STEREO_CONV_FFT_SIZE)
    }

    #[inline]
    #[must_use]
    fn right_partition(&self, p: usize) -> Option<&[Complex<f32>]> {
        let base = p.checked_mul(STEREO_CONV_FFT_SIZE)?;
        self.spec_r.get(base..base + STEREO_CONV_FFT_SIZE)
    }
}

/// Pre-computed bank holding all four calibrated [`StereoIrPreset`] frequency-domain IRs for one
/// sample rate, enabling wait-free `O(1)` zero-alloc, zero-dealloc, zero-FFT RT preset swaps.
#[derive(Debug, Clone)]
pub struct StereoPresetBank {
    sample_rate_hz: f32,
    presets: [Arc<PrecomputedStereoIr>; 4],
}

impl StereoPresetBank {
    /// Returns the process-wide shared `48 kHz` preset bank (built once off-RT on first access).
    #[cfg(feature = "std")]
    #[must_use]
    pub fn shared_48k() -> Arc<Self> {
        Arc::clone(
            SHARED_48K_STEREO_BANK
                .get_or_init(|| Arc::new(Self::build_for_rate(STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ))),
        )
    }

    /// Returns the shared `48 kHz` bank (under `std`) or builds a dedicated bank off-RT for `sample_rate_hz`.
    #[must_use]
    pub fn for_sample_rate(sample_rate_hz: f32) -> Arc<Self> {
        let sr = sanitize_sample_rate(sample_rate_hz);
        #[cfg(feature = "std")]
        if (sr - STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ).abs() <= CANONICAL_48K_EPS_HZ {
            return Self::shared_48k();
        }
        Arc::new(Self::build_for_rate(sr))
    }

    fn build_for_rate(sample_rate_hz: f32) -> Self {
        let build = |preset: StereoIrPreset| {
            let ir = synthesize_stereo_ir(preset, sample_rate_hz);
            Arc::new(PrecomputedStereoIr::from_ir(preset, &ir, false))
        };
        Self {
            sample_rate_hz,
            presets: [
                build(StereoIrPreset::Tunnel),
                build(StereoIrPreset::Cathedral),
                build(StereoIrPreset::Alley),
                build(StereoIrPreset::Cabin),
            ],
        }
    }

    /// Returns the sample rate in Hz for which this bank was synthesized.
    #[inline]
    #[must_use]
    pub const fn sample_rate_hz(&self) -> f32 {
        self.sample_rate_hz
    }

    /// Clones an [`Arc`] handle to the precomputed IR for `preset` in `O(1)` (`0` allocs, `0` FFTs).
    #[inline]
    #[must_use]
    pub fn get(&self, preset: StereoIrPreset) -> Arc<PrecomputedStereoIr> {
        let [tunnel, cathedral, alley, cabin] = &self.presets;
        let slot = match preset {
            StereoIrPreset::Tunnel => tunnel,
            StereoIrPreset::Cathedral => cathedral,
            StereoIrPreset::Alley => alley,
            StereoIrPreset::Cabin => cabin,
        };
        Arc::clone(slot)
    }
}

/// Zero-steady-state-allocation stereo uniformly-partitioned `Fft512` overlap-add convolution reverb.
#[derive(Debug, Clone)]
pub struct StereoPartitionedReverb {
    active_ir: Arc<PrecomputedStereoIr>,
    wet_mix: f32,
    fdl_head: usize,
    stage_pos: usize,
    fdl_spec_l: Vec<Complex<f32>>,
    fdl_spec_r: Vec<Complex<f32>>,
    fft_scratch_l: Vec<Complex<f32>>,
    fft_scratch_r: Vec<Complex<f32>>,
    stage_in_l: [f32; STEREO_CONV_PARTITION_FRAMES],
    stage_in_r: [f32; STEREO_CONV_PARTITION_FRAMES],
    stage_out_l: [f32; STEREO_CONV_PARTITION_FRAMES],
    stage_out_r: [f32; STEREO_CONV_PARTITION_FRAMES],
    overlap_l: [f32; STEREO_CONV_PARTITION_FRAMES],
    overlap_r: [f32; STEREO_CONV_PARTITION_FRAMES],
}

impl StereoPartitionedReverb {
    /// Allocates FDL buffers once off-RT for `preset` at `sample_rate_hz`.
    #[must_use]
    pub fn new(preset: StereoIrPreset, sample_rate_hz: f32) -> Self {
        let sr = sanitize_sample_rate(sample_rate_hz);
        #[cfg(feature = "std")]
        if (sr - STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ).abs() <= CANONICAL_48K_EPS_HZ {
            return Self::new_with_precomputed(StereoPresetBank::shared_48k().get(preset));
        }
        let ir = synthesize_stereo_ir(preset, sr);
        Self::new_with_precomputed(Arc::new(PrecomputedStereoIr::from_ir(preset, &ir, false)))
    }

    /// Allocates FDL buffers once off-RT and binds an already pre-FFT'd [`PrecomputedStereoIr`].
    #[must_use]
    pub fn new_with_precomputed(active_ir: Arc<PrecomputedStereoIr>) -> Self {
        let cap = STEREO_CONV_MAX_PARTITIONS * STEREO_CONV_FFT_SIZE;
        let zero = Complex::new(0.0_f32, 0.0_f32);
        Self {
            active_ir,
            wet_mix: STEREO_CONV_DEFAULT_WET_MIX,
            fdl_head: 0,
            stage_pos: 0,
            fdl_spec_l: vec![zero; cap],
            fdl_spec_r: vec![zero; cap],
            fft_scratch_l: vec![zero; STEREO_CONV_FFT_SIZE],
            fft_scratch_r: vec![zero; STEREO_CONV_FFT_SIZE],
            stage_in_l: [0.0; STEREO_CONV_PARTITION_FRAMES],
            stage_in_r: [0.0; STEREO_CONV_PARTITION_FRAMES],
            stage_out_l: [0.0; STEREO_CONV_PARTITION_FRAMES],
            stage_out_r: [0.0; STEREO_CONV_PARTITION_FRAMES],
            overlap_l: [0.0; STEREO_CONV_PARTITION_FRAMES],
            overlap_r: [0.0; STEREO_CONV_PARTITION_FRAMES],
        }
    }

    /// Wait-free swaps to an already precomputed IR (`0` allocs, `0` FFTs), returning the displaced
    /// [`Arc`] so callers holding a single-owner custom IR can defer-drop it off the audio thread.
    #[must_use]
    pub fn set_precomputed_ir(
        &mut self,
        ir: Arc<PrecomputedStereoIr>,
    ) -> Option<Arc<PrecomputedStereoIr>> {
        if Arc::ptr_eq(&self.active_ir, &ir) {
            return None;
        }
        let prev = core::mem::replace(&mut self.active_ir, ir);
        self.reset();
        Some(prev)
    }

    /// Wait-free binds `ir` and unconditionally zeroes FDL/overlap/staging buffers even on
    /// `Arc::ptr_eq`, returning any displaced [`Arc`] for off-RT disposal.
    #[must_use]
    pub fn set_precomputed_ir_and_reset(
        &mut self,
        ir: Arc<PrecomputedStereoIr>,
    ) -> Option<Arc<PrecomputedStereoIr>> {
        let prev = if Arc::ptr_eq(&self.active_ir, &ir) {
            None
        } else {
            Some(core::mem::replace(&mut self.active_ir, ir))
        };
        self.reset();
        prev
    }

    /// Wait-free switches preset from an already pre-built [`StereoPresetBank`] (`0` allocs/FFTs
    /// at any sample rate and on `no_std`), returning the displaced [`Arc`] for off-RT disposal.
    #[must_use]
    pub fn set_preset_from_bank(
        &mut self,
        bank: &StereoPresetBank,
        preset: StereoIrPreset,
    ) -> Option<Arc<PrecomputedStereoIr>> {
        self.set_precomputed_ir(bank.get(preset))
    }

    /// Loads a custom time-domain IR off the audio thread.
    pub fn load_impulse_response(&mut self, preset: StereoIrPreset, ir: &StereoImpulseResponse) {
        self.active_ir = Arc::new(PrecomputedStereoIr::from_ir(preset, ir, true));
        self.reset();
    }

    /// Switches to `preset` off the audio thread (for real-time audio threads, use
    /// [`Self::set_preset_from_bank`] or [`Self::set_precomputed_ir`] with a pre-built bank).
    pub fn set_preset(&mut self, preset: StereoIrPreset) {
        let sr = self.active_ir.sample_rate_hz();
        if !self.active_ir.is_custom()
            && self.active_ir.preset() == preset
            && self.active_ir.partition_count() == preset.partition_count_for_sample_rate(sr)
        {
            return;
        }
        #[cfg(feature = "std")]
        if (sr - STEREO_CONV_DEFAULT_SAMPLE_RATE_HZ).abs() <= CANONICAL_48K_EPS_HZ {
            self.active_ir = StereoPresetBank::shared_48k().get(preset);
            self.reset();
            return;
        }
        let ir = synthesize_stereo_ir(preset, sr);
        self.active_ir = Arc::new(PrecomputedStereoIr::from_ir(preset, &ir, false));
        self.reset();
    }

    /// Sets wet output gain in `[0.0, 1.0]`.
    pub const fn set_wet_mix(&mut self, wet_mix: f32) {
        self.wet_mix = sanitize_clamp(wet_mix, 0.0, 0.0, 1.0);
    }

    /// Returns wet output gain in `[0.0, 1.0]`.
    #[inline]
    #[must_use]
    pub const fn wet_mix(&self) -> f32 {
        self.wet_mix
    }

    /// Returns active [`StereoIrPreset`].
    #[inline]
    #[must_use]
    pub fn active_preset(&self) -> StereoIrPreset {
        self.active_ir.preset()
    }

    /// Returns active `256`-frame partition count.
    #[inline]
    #[must_use]
    pub fn partition_count(&self) -> usize {
        self.active_ir.partition_count()
    }

    /// Returns total IR tail length in stereo frames.
    #[inline]
    #[must_use]
    pub fn tail_frames(&self) -> usize {
        self.active_ir.partition_count() * STEREO_CONV_PARTITION_FRAMES
    }

    /// Clears FDL spectra, staging buffers, and overlap tails (`0` heap allocations).
    pub fn reset(&mut self) {
        let zero = Complex::new(0.0_f32, 0.0_f32);
        self.fdl_spec_l.fill(zero);
        self.fdl_spec_r.fill(zero);
        self.fft_scratch_l.fill(zero);
        self.fft_scratch_r.fill(zero);
        self.stage_in_l.fill(0.0);
        self.stage_in_r.fill(0.0);
        self.stage_out_l.fill(0.0);
        self.stage_out_r.fill(0.0);
        self.overlap_l.fill(0.0);
        self.overlap_r.fill(0.0);
        self.fdl_head = 0;
        self.stage_pos = 0;
    }

    /// Processes a single stereo frame with zero heap allocations.
    #[inline]
    #[must_use]
    pub fn process_sample(&mut self, left: f32, right: f32) -> StereoFrame {
        let pos = self.stage_pos;
        let out_l = match self.stage_out_l.get(pos) {
            Some(&v) => v * self.wet_mix,
            None => 0.0,
        };
        let out_r = match self.stage_out_r.get(pos) {
            Some(&v) => v * self.wet_mix,
            None => 0.0,
        };
        if let (Some(dst_l), Some(dst_r)) =
            (self.stage_in_l.get_mut(pos), self.stage_in_r.get_mut(pos))
        {
            *dst_l = sanitize_finite_zero(left);
            *dst_r = sanitize_finite_zero(right);
        }
        self.stage_pos = pos + 1;
        if self.stage_pos >= STEREO_CONV_PARTITION_FRAMES {
            self.convolve_staged_partition();
            self.stage_pos = 0;
        }
        StereoFrame {
            left: out_l,
            right: out_r,
        }
    }

    /// Processes a contiguous stereo block with zero heap allocations using partition-chunked
    /// SIMD copies, [`simd_complex_mac`], and runtime-dispatched [`tb_simd::scale`].
    pub fn process_block_stereo(
        &mut self,
        dry_l: &[f32],
        dry_r: &[f32],
        wet_l: &mut [f32],
        wet_r: &mut [f32],
    ) {
        let total = dry_l
            .len()
            .min(dry_r.len())
            .min(wet_l.len())
            .min(wet_r.len());
        let mut cursor = 0_usize;
        while cursor < total {
            let space = STEREO_CONV_PARTITION_FRAMES.saturating_sub(self.stage_pos);
            let count = space.min(total - cursor);
            let pos = self.stage_pos;
            if let (Some(out_l), Some(out_r), Some(src_out_l), Some(src_out_r)) = (
                wet_l.get_mut(cursor..cursor + count),
                wet_r.get_mut(cursor..cursor + count),
                self.stage_out_l.get(pos..pos + count),
                self.stage_out_r.get(pos..pos + count),
            ) {
                out_l.copy_from_slice(src_out_l);
                out_r.copy_from_slice(src_out_r);
                if (self.wet_mix - 1.0).abs() > 1.0e-6 {
                    tb_simd::scale(out_l, self.wet_mix);
                    tb_simd::scale(out_r, self.wet_mix);
                }
            }
            if let (Some(in_l), Some(in_r), Some(dst_in_l), Some(dst_in_r)) = (
                dry_l.get(cursor..cursor + count),
                dry_r.get(cursor..cursor + count),
                self.stage_in_l.get_mut(pos..pos + count),
                self.stage_in_r.get_mut(pos..pos + count),
            ) {
                copy_sanitized_finite(in_l, dst_in_l);
                copy_sanitized_finite(in_r, dst_in_r);
            }
            cursor += count;
            self.stage_pos += count;
            if self.stage_pos >= STEREO_CONV_PARTITION_FRAMES {
                self.convolve_staged_partition();
                self.stage_pos = 0;
            }
        }
    }

    fn convolve_staged_partition(&mut self) {
        let zero = Complex::new(0.0_f32, 0.0_f32);
        let head_base = self.fdl_head * STEREO_CONV_FFT_SIZE;
        if let (Some(fdl_l), Some(fdl_r)) = (
            self.fdl_spec_l
                .get_mut(head_base..head_base + STEREO_CONV_FFT_SIZE),
            self.fdl_spec_r
                .get_mut(head_base..head_base + STEREO_CONV_FFT_SIZE),
        ) {
            fdl_l.fill(zero);
            fdl_r.fill(zero);
            for ((dst_l, &sl), (dst_r, &sr)) in fdl_l
                .iter_mut()
                .zip(&self.stage_in_l)
                .zip(fdl_r.iter_mut().zip(&self.stage_in_r))
            {
                *dst_l = Complex::new(sl, 0.0);
                *dst_r = Complex::new(sr, 0.0);
            }
            Fft512::forward(fdl_l);
            Fft512::forward(fdl_r);
        }

        self.fft_scratch_l.fill(zero);
        self.fft_scratch_r.fill(zero);
        let partitions = self.active_ir.partition_count();
        for p in 0..partitions {
            let slot =
                (self.fdl_head + STEREO_CONV_MAX_PARTITIONS - p) & (STEREO_CONV_MAX_PARTITIONS - 1);
            let fdl_base = slot * STEREO_CONV_FFT_SIZE;
            if let (Some(in_l), Some(in_r), Some(ir_l), Some(ir_r)) = (
                self.fdl_spec_l
                    .get(fdl_base..fdl_base + STEREO_CONV_FFT_SIZE),
                self.fdl_spec_r
                    .get(fdl_base..fdl_base + STEREO_CONV_FFT_SIZE),
                self.active_ir.left_partition(p),
                self.active_ir.right_partition(p),
            ) {
                simd_complex_mac(&mut self.fft_scratch_l, in_l, ir_l);
                simd_complex_mac(&mut self.fft_scratch_r, in_r, ir_r);
            }
        }

        Fft512::inverse(&mut self.fft_scratch_l);
        Fft512::inverse(&mut self.fft_scratch_r);

        ola_flush_simd4(
            &self.fft_scratch_l,
            &mut self.overlap_l,
            &mut self.stage_out_l,
        );
        ola_flush_simd4(
            &self.fft_scratch_r,
            &mut self.overlap_r,
            &mut self.stage_out_r,
        );

        self.fdl_head = (self.fdl_head + 1) & (STEREO_CONV_MAX_PARTITIONS - 1);
    }
}

#[inline]
fn copy_sanitized_finite(src: &[f32], dst: &mut [f32]) {
    for (&s, d) in src.iter().zip(dst.iter_mut()) {
        *d = sanitize_finite_zero(s);
    }
}

#[inline]
fn ola_flush_simd4(
    ifft: &[Complex<f32>],
    overlap: &mut [f32; STEREO_CONV_PARTITION_FRAMES],
    stage_out: &mut [f32; STEREO_CONV_PARTITION_FRAMES],
) {
    let floor = f32x4::splat(DENORMAL_FLOOR);
    let zero = f32x4::ZERO;
    let Some((first_half, second_half)) = ifft.split_at_checked(STEREO_CONV_PARTITION_FRAMES)
    else {
        return;
    };
    for ((([a0, a1, a2, a3], [b0, b1, b2, b3]), ov4), out4) in first_half
        .as_chunks::<4>()
        .0
        .iter()
        .zip(second_half.as_chunks::<4>().0)
        .zip(overlap.as_chunks_mut::<4>().0)
        .zip(stage_out.as_chunks_mut::<4>().0)
    {
        let head = f32x4::from_array([
            sanitize_finite_zero(a0.re),
            sanitize_finite_zero(a1.re),
            sanitize_finite_zero(a2.re),
            sanitize_finite_zero(a3.re),
        ]);
        let prev = f32x4::from_array(*ov4);
        let sum = head + prev;
        let flushed_out = sum.abs().simd_ge(floor).select(sum, zero);
        *out4 = flushed_out.to_array();

        let tail = f32x4::from_array([
            sanitize_finite_zero(b0.re),
            sanitize_finite_zero(b1.re),
            sanitize_finite_zero(b2.re),
            sanitize_finite_zero(b3.re),
        ]);
        let flushed_tail = tail.abs().simd_ge(floor).select(tail, zero);
        *ov4 = flushed_tail.to_array();
    }
}
